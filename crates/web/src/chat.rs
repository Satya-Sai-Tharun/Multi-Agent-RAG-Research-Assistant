use leptos::{ev::SubmitEvent, prelude::*, task::spawn_local};
use web_sys::AbortController;

use crate::{
    api::{self, Citation, Message, MessageStatus, Role, Stage, StreamEvent, Verdict},
    icons::{self, Icon},
    markdown,
};

const SUGGESTIONS: [&str; 4] = [
    "What are the main findings of this document?",
    "Summarize the methodology used.",
    "What conclusions does the author draw?",
    "Identify the key risk factors discussed.",
];
const STOPPED: &str = "Stopped. This answer is incomplete.";
const UNCITED: &str = "This answer names no source in your documents. Do not rely on it.";

/// One question and its answer. Each part is its own signal, so a token redraws only the
/// paragraph it belongs to.
#[derive(Clone)]
struct Turn {
    id: usize,
    question: String,
    /// Paragraphs of Markdown. Only the last one still grows.
    blocks: ArcRwSignal<Vec<ArcRwSignal<String>>>,
    stage: ArcRwSignal<Option<Stage>>,
    citations: ArcRwSignal<Vec<Citation>>,
    notice: ArcRwSignal<Option<String>>,
}

impl Turn {
    fn new(id: usize, question: String) -> Self {
        Self {
            id,
            question,
            blocks: ArcRwSignal::new(Vec::new()),
            stage: ArcRwSignal::new(None),
            citations: ArcRwSignal::new(Vec::new()),
            notice: ArcRwSignal::new(None),
        }
    }

    fn push(&self, token: &str) {
        let mut last = match self.blocks.with_untracked(|blocks| blocks.last().cloned()) {
            Some(last) => last,
            None => self.start_block(String::new()),
        };
        last.update(|text| text.push_str(token));
        while let Some(end) = last.with_untracked(|text| markdown::block_end(text)) {
            let mut rest = String::new();
            last.update(|text| rest = text.split_off(end));
            last = self.start_block(rest);
        }
    }

    fn start_block(&self, text: String) -> ArcRwSignal<String> {
        let block = ArcRwSignal::new(text);
        self.blocks.update(|blocks| blocks.push(block.clone()));
        block
    }

    fn fill(&self, answer: Message) {
        self.push(&answer.content);
        self.citations.set(answer.citations);
        self.notice.set(match (answer.status, answer.verdict) {
            (MessageStatus::Cancelled, _) => Some(STOPPED.into()),
            (MessageStatus::Failed, _) => Some("This answer failed. Ask again.".into()),
            (_, Some(Verdict::Uncited)) => Some(UNCITED.into()),
            _ => None,
        });
    }
}

fn saved(messages: Vec<Message>) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    for message in messages {
        match (message.role, turns.last()) {
            (Role::Assistant, Some(turn)) => turn.fill(message),
            _ => turns.push(Turn::new(turns.len(), message.content)),
        }
    }
    turns
}

/// `conversation` is None for a new one, which the server creates with the first question.
#[component]
pub fn Chat(
    conversation: Option<String>,
    can_ask: Signal<bool>,
    on_started: impl Fn(String) + Copy + 'static,
) -> impl IntoView {
    let turns = RwSignal::new(Vec::<Turn>::new());
    let loading = RwSignal::new(conversation.is_some());
    let load_error = RwSignal::new(None::<String>);
    let input = RwSignal::new(String::new());
    let running = RwSignal::new_local(None::<AbortController>);
    // Read out once per answer. A live region around the text would read every token.
    let announcement = RwSignal::new("");
    let conversation = StoredValue::new(conversation);

    if let Some(id) = conversation.get_value() {
        spawn_local(async move {
            let result = api::messages(&id).await;
            if turns.is_disposed() {
                return;
            }
            match result {
                Ok(messages) => turns.set(saved(messages)),
                Err(error) => load_error.set(Some(error.message)),
            }
            loading.set(false);
        });
    }
    let stop = move || {
        running.with_untracked(|running| {
            if let Some(controller) = running {
                controller.abort();
            }
        });
    };
    on_cleanup(stop);

    let is_running = move || running.with(Option::is_some);
    let cannot_send = move || input.with(|text| text.trim().is_empty()) || !can_ask.get();
    let send = move || {
        let question = input.get_untracked().trim().to_owned();
        let blocked = question.is_empty()
            || !can_ask.get_untracked()
            || loading.get_untracked()
            || running.with_untracked(Option::is_some);
        if blocked {
            return;
        }
        let Ok(controller) = AbortController::new() else {
            return;
        };
        let turn = Turn::new(turns.with_untracked(Vec::len), question.clone());
        turn.stage.set(Some(Stage::Searching));
        turns.update(|turns| turns.push(turn.clone()));
        input.set(String::new());
        announcement.set("");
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
                        // The chat may have been closed while the server was still answering.
                        if current.is_none() && !turns.is_disposed() {
                            conversation.set_value(Some(conversation_id.clone()));
                            on_started(conversation_id);
                        }
                    }
                    StreamEvent::Stage { name } => turn.stage.set(Some(name)),
                    StreamEvent::Token { text } => turn.push(&text),
                    StreamEvent::Citations { items } => turn.citations.set(items),
                    StreamEvent::Done { .. } | StreamEvent::Error { .. } => {}
                },
            )
            .await;
            if turns.is_disposed() {
                return;
            }
            let notice = match result {
                _ if signal.aborted() => Some(STOPPED.to_owned()),
                Ok(Verdict::Uncited) => Some(UNCITED.to_owned()),
                Ok(_) => None,
                Err(error) => Some(error.message),
            };
            announcement.set(if notice.is_some() {
                "Answer incomplete or without a source."
            } else {
                "Answer ready."
            });
            turn.notice.set(notice);
            turn.stage.set(None);
            running.set(None);
        });
    };

    view! {
        <div class="chat-log flex-1 px-4 sm:px-10 pt-8 pb-4">
            <div class="max-w-5xl mx-auto">
                {move || load_error.get().map(|message| view! {
                    <p role="alert" class="text-center text-[var(--error)]">{message}</p>
                })}
                <Show when=move || loading.get()>
                    <div class="spinner mx-auto" role="status" aria-label="Loading"></div>
                </Show>
                <Show when=move || turns.with(Vec::is_empty) && !loading.get() && load_error.with(Option::is_none)>
                    <Welcome can_ask input />
                </Show>
                <For each=move || turns.get() key=|turn| turn.id let:turn>
                    <TurnView turn />
                </For>
            </div>
        </div>
        <p class="sr-only" role="status">{move || announcement.get()}</p>
        <form
            class="px-4 sm:px-10 pb-6 pt-2 w-full max-w-5xl mx-auto"
            on:submit=move |event: SubmitEvent| {
                event.prevent_default();
                send();
            }
        >
            <div class="floating-input flex items-end gap-2 px-4 py-3">
                <textarea
                    id="chat-input"
                    rows="1"
                    class="input-field flex-1 !py-1 !px-0 max-h-48 [field-sizing:content]"
                    aria-label="Question"
                    placeholder=move || if can_ask.get() {
                        "Ask anything about your documents..."
                    } else {
                        "Add a document first, then ask about it."
                    }
                    disabled=move || !can_ask.get()
                    bind:value=input
                    on:keydown=move |event| {
                        // While composing, for example Japanese, Enter accepts the word.
                        if event.key() == "Enter" && !event.shift_key() && !event.is_composing() {
                            event.prevent_default();
                            send();
                        }
                    }
                />
                <Show
                    when=is_running
                    fallback=move || view! {
                        <button
                            id="chat-send"
                            type="submit"
                            aria-label="Send"
                            class="w-9 h-9 rounded-full flex items-center justify-center text-white bg-(image:--accent-gradient) cursor-pointer disabled:opacity-40"
                            disabled=cannot_send
                        >
                            <Icon name=icons::ARROW_UP size=17 />
                        </button>
                    }
                >
                    <button
                        id="chat-stop"
                        type="button"
                        aria-label="Stop"
                        class="w-9 h-9 rounded-full flex items-center justify-center text-white bg-(image:--accent-gradient) cursor-pointer"
                        on:click=move |_| stop()
                    >
                        <Icon name=icons::SQUARE size=13 />
                    </button>
                </Show>
            </div>
            <p class="text-center mt-2 text-[11px] tracking-wide text-[var(--text-muted)]">
                "Answers can be wrong. Check them against the cited pages."
            </p>
        </form>
    }
}

#[component]
fn Welcome(can_ask: Signal<bool>, input: RwSignal<String>) -> impl IntoView {
    view! {
        <div class="flex flex-col items-center justify-center min-h-[60vh] gap-8 text-center animate-in">
            <Icon name=icons::SPARKLES size=40 class="text-[var(--accent-primary)]" />
            <div class="max-w-md">
                <h2 class="text-2xl font-bold mb-3">"Ask your documents"</h2>
                <p class="text-[var(--text-secondary)]">
                    {move || if can_ask.get() {
                        "Answers name the pages they came from."
                    } else {
                        "Upload a PDF or add a web link in the sidebar to start."
                    }}
                </p>
            </div>
            <Show when=move || can_ask.get()>
                <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 max-w-xl w-full">
                    {SUGGESTIONS.map(|text| view! {
                        <button class="btn-secondary !justify-start text-left !text-[13px]" on:click=move |_| input.set(text.into())>
                            {text}
                        </button>
                    }).collect_view()}
                </div>
            </Show>
        </div>
    }
}

#[component]
fn TurnView(turn: Turn) -> impl IntoView {
    let Turn {
        question,
        blocks,
        stage,
        citations,
        notice,
        ..
    } = turn;
    let avatar = "w-9 h-9 rounded flex-shrink-0 flex items-center justify-center";
    view! {
        <article class="mb-8">
            <div class="flex gap-4 mb-8">
                <p class="flex-1 min-w-0 px-5 py-4 rounded-lg whitespace-pre-wrap [overflow-wrap:anywhere] bg-[var(--bg-card-high)] border border-[var(--border-medium)]">
                    <span class="sr-only">"You asked: "</span>
                    {question}
                </p>
                <div class=format!("{avatar} bg-[var(--bg-card-high)]")><Icon name=icons::USER size=16 /></div>
            </div>
            <div class="flex gap-4">
                <div class=format!("{avatar} text-white bg-(image:--accent-gradient)")><Icon name=icons::BOT size=18 /></div>
                <div class="flex-1 min-w-0 flex flex-col gap-2 pt-1">
                    {move || stage.get().map(|stage| {
                        let (icon, text) = match stage {
                            Stage::Searching => (icons::DATABASE, "Searching your documents"),
                            Stage::Answering => (icons::LOADER, "Writing the answer"),
                        };
                        view! {
                            <p class="flex items-center gap-1.5 text-xs font-medium text-[var(--accent-primary)]">
                                <Icon name=icon size=12 class="animate-pulse" />
                                {text}
                            </p>
                        }
                    })}
                    <div class="answer">
                        <For
                            each=move || blocks.get().into_iter().enumerate()
                            key=|(index, _)| *index
                            children=|(_, text)| view! {
                                <div inner_html=move || text.with(|text| markdown::render(text))></div>
                            }
                        />
                    </div>
                    {move || notice.get().map(|text| view! {
                        <p class="notice flex items-center gap-1.5 text-[13px] text-[var(--warning)]">
                            <Icon name=icons::WARNING size=13 />
                            {text}
                        </p>
                    })}
                    {move || {
                        let citations = citations.get();
                        (!citations.is_empty()).then(|| view! { <Sources citations /> })
                    }}
                </div>
            </div>
        </article>
    }
}

#[component]
fn Sources(citations: Vec<Citation>) -> impl IntoView {
    let count = match citations.len() {
        1 => "1 source".to_owned(),
        n => format!("{n} sources"),
    };
    view! {
        <details class="sources" open>
            <summary class="text-[12px] font-medium text-[var(--text-muted)] cursor-pointer w-fit">{count}</summary>
            <ul class="mt-2 grid grid-cols-1 sm:grid-cols-2 gap-2">
                {citations.into_iter().map(|citation| view! { <Source citation /> }).collect_view()}
            </ul>
        </details>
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
    // Only PDFs have pages. For anything else the quote is what was read.
    let label = match page {
        Some(page) => view! {
            <a
                class="source-name flex items-center gap-1.5 underline"
                href=format!("/api/documents/{document_id}/file#page={page}")
                target="_blank"
                rel="noreferrer"
            >
                {format!("[{marker}] {document_name}, page {page}")}
                <Icon name=icons::EXTERNAL size=12 />
            </a>
        }
        .into_any(),
        None => {
            view! { <p class="source-name">{format!("[{marker}] {document_name}")}</p> }.into_any()
        }
    };
    view! {
        <li class="citation-card flex-col !items-start min-w-0">
            {label}
            <blockquote class="text-[12px] whitespace-pre-wrap max-h-40 overflow-y-auto" tabindex="0">{quote}</blockquote>
        </li>
    }
}
