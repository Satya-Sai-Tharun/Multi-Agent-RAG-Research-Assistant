//! Gate 4 spike: the chat screen alone, to decide between Leptos and Next.js.

mod api;
mod markdown;

use api::{Citation, StreamEvent};
use leptos::{ev::SubmitEvent, prelude::*, task::spawn_local};
use web_sys::AbortController;

fn main() {
    mount_to_body(App);
}

#[component]
fn App() -> impl IntoView {
    let signed_in = RwSignal::new(None::<bool>);
    spawn_local(async move { signed_in.set(Some(api::signed_in().await)) });
    view! {
        <main>
            {move || match signed_in.get() {
                None => view! { <p>"Loading"</p> }.into_any(),
                Some(false) => view! { <Login on_enter=move || signed_in.set(Some(true)) /> }.into_any(),
                Some(true) => view! { <Chat /> }.into_any(),
            }}
        </main>
    }
}

#[component]
fn Login(on_enter: impl Fn() + Copy + 'static) -> impl IntoView {
    let email = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        spawn_local(async move {
            match api::log_in(&email.get_untracked(), &password.get_untracked()).await {
                Ok(()) => on_enter(),
                Err(message) => error.set(Some(message)),
            }
        });
    };
    view! {
        <form on:submit=submit>
            <input id="login-email" type="email" required aria-label="Email" autocomplete="username" bind:value=email />
            <input id="login-password" type="password" required aria-label="Password" autocomplete="current-password" bind:value=password />
            <button type="submit">"Sign in"</button>
        </form>
        {move || error.get().map(|message| view! { <p role="alert" class="notice">{message}</p> })}
    }
}

/// One question and its answer. Each part is its own signal, so a token touches one node.
#[derive(Clone, Copy)]
struct Turn {
    id: usize,
    question: StoredValue<String>,
    blocks: RwSignal<Vec<RwSignal<String>>>,
    stage: RwSignal<String>,
    citations: RwSignal<Vec<Citation>>,
    notice: RwSignal<Option<String>>,
}

impl Turn {
    fn push(&self, token: &str) {
        if self.blocks.with_untracked(Vec::is_empty) {
            self.blocks
                .update(|blocks| blocks.push(RwSignal::new(String::new())));
        }
        let Some(mut last) = self.blocks.with_untracked(|blocks| blocks.last().copied()) else {
            return;
        };
        last.update(|text| text.push_str(token));
        while let Some(end) = last.with_untracked(|text| markdown::block_end(text)) {
            let rest = last
                .try_update(|text| text.split_off(end))
                .unwrap_or_default();
            last = RwSignal::new(rest);
            self.blocks.update(|blocks| blocks.push(last));
        }
    }
}

#[component]
fn Chat() -> impl IntoView {
    let turns = RwSignal::new(Vec::<Turn>::new());
    let input = RwSignal::new(String::new());
    let running = RwSignal::new_local(None::<AbortController>);
    let conversation = StoredValue::new(None::<String>);
    // Read out once per answer. A live region around the text would read every token.
    let announcement = RwSignal::new("");

    let send = move || {
        let question = input.get_untracked().trim().to_owned();
        if question.is_empty() || running.with_untracked(Option::is_some) {
            return;
        }
        let Ok(controller) = AbortController::new() else {
            return;
        };
        let turn = Turn {
            id: turns.with_untracked(Vec::len),
            question: StoredValue::new(question.clone()),
            blocks: RwSignal::new(Vec::new()),
            stage: RwSignal::new("searching".into()),
            citations: RwSignal::new(Vec::new()),
            notice: RwSignal::new(None),
        };
        turns.update(|turns| turns.push(turn));
        input.set(String::new());
        let signal = controller.signal();
        running.set(Some(controller));
        spawn_local(async move {
            let current = conversation.get_value();
            let result = api::ask(
                &question,
                current.as_deref(),
                &signal,
                |event| match event {
                    StreamEvent::Started { conversation_id } => {
                        conversation.set_value(Some(conversation_id));
                    }
                    StreamEvent::Stage { name } => turn.stage.set(name),
                    StreamEvent::Token { text } => turn.push(&text),
                    StreamEvent::Citations { items } => turn.citations.set(items),
                    StreamEvent::Done { verdict } if verdict == "uncited" => turn.notice.set(Some(
                        "This answer names no source in your documents. Do not rely on it.".into(),
                    )),
                    StreamEvent::Done { .. } | StreamEvent::Error { .. } => {}
                },
            )
            .await;
            if signal.aborted() {
                turn.notice
                    .set(Some("Stopped. This answer is incomplete.".into()));
            } else if let Err(message) = result {
                turn.notice.set(Some(message));
            }
            turn.stage.set(String::new());
            announcement.set(if turn.notice.with_untracked(Option::is_some) {
                "Answer incomplete or without a source."
            } else {
                "Answer ready."
            });
            running.set(None);
        });
    };
    let stop = move || {
        running.with_untracked(|controller| {
            if let Some(controller) = controller {
                controller.abort();
            }
        });
    };

    view! {
        <div class="log">
            <For each=move || turns.get() key=|turn| turn.id let:turn>
                <TurnView turn />
            </For>
        </div>
        <p class="visually-hidden" role="status">{move || announcement.get()}</p>
        <form on:submit=move |event: SubmitEvent| {
            event.prevent_default();
            send();
        }>
            <textarea
                id="chat-input"
                rows="1"
                aria-label="Question"
                bind:value=input
                on:keydown=move |event| {
                    if event.key() == "Enter" && !event.shift_key() {
                        event.prevent_default();
                        send();
                    }
                }
            />
            {move || if running.with(Option::is_some) {
                view! { <button id="chat-stop" type="button" on:click=move |_| stop()>"Stop"</button> }.into_any()
            } else {
                view! { <button id="chat-send" type="submit">"Send"</button> }.into_any()
            }}
        </form>
    }
}

#[component]
fn TurnView(turn: Turn) -> impl IntoView {
    view! {
        <p class="user">{turn.question.get_value()}</p>
        <div class="answer">
            <For
                each=move || turn.blocks.get().into_iter().enumerate()
                key=|(index, _)| *index
                children=|(_, text)| view! {
                    <div inner_html=move || text.with(|text| markdown::render(text)) />
                }
            />
        </div>
        {move || match turn.stage.get().as_str() {
            "searching" => Some("Searching your documents"),
            "answering" => Some("Writing the answer"),
            _ => None,
        }.map(|text| view! { <p class="stage">{text}</p> })}
        {move || turn.notice.get().map(|text| view! { <p class="notice">{text}</p> })}
        <ul class="sources">
            {move || turn.citations.get().into_iter().map(|citation| view! { <Source citation /> }).collect_view()}
        </ul>
    }
}

#[component]
fn Source(citation: Citation) -> impl IntoView {
    let Citation {
        marker,
        document_id,
        document_name,
        page,
        quote,
    } = citation;
    // Only PDFs have pages. For a web page the quote is what was read.
    let label = match page {
        Some(page) => view! {
            <a href=format!("/api/documents/{document_id}/file#page={page}") target="_blank" rel="noreferrer">
                {format!("[{marker}] {document_name}, page {page}")}
            </a>
        }
        .into_any(),
        None => view! { <span>{format!("[{marker}] {document_name}")}</span> }.into_any(),
    };
    view! { <li>{label}<blockquote>{quote}</blockquote></li> }
}
