//! The web app. It runs in the browser and is served by `rag serve`.

mod api;
mod chat;
mod documents;
mod icons;
mod login;
mod markdown;
mod status_bar;
mod upload;

use api::Conversation;
use chat::Chat;
use documents::Documents;
use icons::Icon;
use leptos::{ev, prelude::*, task::spawn_local};
use login::Login;
use status_bar::StatusBar;
use upload::Upload;

fn main() {
    mount_to_body(App);
}

#[derive(Clone, PartialEq)]
enum Access {
    Checking,
    SetUp,
    LogIn,
    In,
    Error(String),
}

#[component]
fn App() -> impl IntoView {
    let access = RwSignal::new(Access::Checking);
    let check = move || {
        access.set(Access::Checking);
        spawn_local(async move {
            access.set(match api::signed_in().await {
                Ok(true) => Access::In,
                Ok(false) => match api::setup_needed().await {
                    Ok(true) => Access::SetUp,
                    Ok(false) => Access::LogIn,
                    Err(error) => Access::Error(error.message),
                },
                Err(error) => Access::Error(error.message),
            });
        });
    };
    // The first web app kept every chat in the browser. They live on the server now.
    if let Ok(Some(storage)) = window().local_storage() {
        // Nothing to do if the browser refuses: the entry is only left over.
        let _ = storage.remove_item("rag-app-storage");
    }
    let signed_out = window_event_listener_untyped(api::SIGNED_OUT, move |_| {
        if access.get_untracked() == Access::In {
            access.set(Access::LogIn);
        }
    });
    on_cleanup(move || signed_out.remove());
    check();

    move || match access.get() {
        Access::In => view! { <Workspace on_leave=move || access.set(Access::LogIn) /> }.into_any(),
        state @ (Access::SetUp | Access::LogIn) => view! {
            <Login setup=state == Access::SetUp on_enter=move || access.set(Access::In) />
        }
        .into_any(),
        Access::Checking => view! {
            <main class="flex h-screen items-center justify-center">
                <div class="spinner" role="status" aria-label="Loading"></div>
            </main>
        }
        .into_any(),
        Access::Error(message) => view! {
            <main class="flex h-screen flex-col items-center justify-center gap-4">
                <p role="alert" class="text-[var(--error)]">{message}</p>
                <button class="btn-secondary" on:click=move |_| check()>"Try again"</button>
            </main>
        }
        .into_any(),
    }
}

/// The open conversation is the part after # in the address, so it survives a reload and
/// can be bookmarked.
fn conversation_in_address() -> Option<String> {
    let hash = window().location().hash().unwrap_or_default();
    let id = hash.trim_start_matches('#');
    (!id.is_empty()).then(|| id.to_owned())
}

fn set_address(conversation: &str) {
    // Fails only for an address the browser cannot parse, and an ID is always valid.
    let _ = window().location().set_hash(conversation);
}

#[component]
fn Workspace(on_leave: impl Fn() + Copy + 'static) -> impl IntoView {
    let conversations = RwSignal::new(Vec::<Conversation>::new());
    let error = RwSignal::new(None::<String>);
    let ready_documents = RwSignal::new(0_usize);
    let uploads = RwSignal::new(0_u32);
    let active = RwSignal::new(conversation_in_address());
    // Counts opened chats. It stays the same when a new conversation gets its ID, so the
    // answer keeps streaming.
    let opened = RwSignal::new(0_u32);

    let load = move || {
        spawn_local(async move {
            match api::conversations().await {
                Ok(list) => {
                    conversations.set(list);
                    error.set(None);
                }
                Err(failure) => error.set(Some(failure.message)),
            }
        });
    };
    load();

    let address = window_event_listener(ev::hashchange, move |_| {
        let id = conversation_in_address();
        if id != active.get_untracked() {
            active.set(id);
            opened.update(|count| *count += 1);
        }
    });
    on_cleanup(move || address.remove());

    let on_started = move |id: String| {
        active.set(Some(id.clone()));
        set_address(&id);
        load();
    };
    let new_chat = move |_| {
        if active.get_untracked().is_none() {
            return;
        }
        set_address("");
    };
    let remove = move |id: String| {
        spawn_local(async move {
            match api::delete_conversation(&id).await {
                Ok(()) => {
                    if active.get_untracked().as_ref() == Some(&id) {
                        set_address("");
                    }
                    load();
                }
                Err(failure) => error.set(Some(failure.message)),
            }
        });
    };
    let log_out = move |_| {
        spawn_local(async move {
            match api::log_out().await {
                Ok(()) => on_leave(),
                Err(failure) => error.set(Some(failure.message)),
            }
        });
    };
    let title = move || {
        conversations
            .get()
            .into_iter()
            .find(|conversation| Some(&conversation.id) == active.get().as_ref())
            .map_or_else(
                || "Research Chat".to_owned(),
                |conversation| conversation.title,
            )
    };

    view! {
        <div class="flex h-screen overflow-hidden">
            <aside class="sidebar overflow-y-auto">
                <div class="px-5 pt-6 pb-4 flex items-center gap-3">
                    <div class="w-8 h-8 rounded flex items-center justify-center flex-shrink-0 text-white bg-(image:--accent-gradient)">
                        <Icon name=icons::BRAIN size=16 />
                    </div>
                    <h1 class="text-[13px] font-bold tracking-tight">"RAG Research"</h1>
                </div>
                <div class="divider mx-4"></div>
                <div class="px-3 mb-3">
                    <button id="new-chat-btn" class="btn-primary w-full" on:click=new_chat>
                        <Icon name=icons::PLUS size=15 />
                        "New Chat"
                    </button>
                </div>
                <nav class="flex-1 px-2 mb-2" aria-label="Conversations">
                    <h2 class="text-[10px] tracking-widest uppercase px-2 mb-2 !text-[var(--text-muted)]">
                        "Conversations"
                    </h2>
                    <Show
                        when=move || conversations.with(|list| !list.is_empty())
                        fallback=|| view! {
                            <p class="text-[12px] px-2 py-4 text-center text-[var(--text-muted)]">"No conversations yet"</p>
                        }
                    >
                        <ul class="space-y-0.5">
                            <For each=move || conversations.get() key=|conversation| conversation.id.clone() let:conversation>
                                <ConversationItem conversation active remove />
                            </For>
                        </ul>
                    </Show>
                </nav>
                <div class="divider mx-4"></div>
                <div class="px-3 pb-2 space-y-3">
                    <Upload on_added=move || uploads.update(|count| *count += 1) />
                    <Documents uploads=uploads.into() ready=ready_documents.write_only() />
                </div>
                <div class="px-4 py-3 mt-auto border-t border-[var(--border-subtle)]">
                    {move || error.get().map(|message| view! {
                        <p role="alert" class="text-[11px] mb-2 text-[var(--error)]">{message}</p>
                    })}
                    <button id="log-out-btn" class="flex items-center gap-2 text-[11px] text-[var(--text-muted)] cursor-pointer" on:click=log_out>
                        <Icon name=icons::LOG_OUT size=11 />
                        "Sign out"
                    </button>
                </div>
            </aside>
            <main class="flex-1 flex flex-col overflow-hidden">
                <header class="flex items-center justify-between gap-4 px-6 py-3 border-b border-[var(--border-subtle)]">
                    <p class="flex items-center gap-2 min-w-0 text-[13px] font-medium text-[var(--text-secondary)]">
                        <Icon name=icons::CHEVRON_RIGHT size=14 />
                        <span class="truncate">{title}</span>
                    </p>
                    <StatusBar />
                </header>
                {move || {
                    opened.track();
                    view! {
                        <Chat
                            conversation=active.get_untracked()
                            can_ask=Signal::derive(move || ready_documents.get() > 0)
                            on_started
                        />
                    }
                }}
            </main>
        </div>
    }
}

#[component]
fn ConversationItem(
    conversation: Conversation,
    active: RwSignal<Option<String>>,
    remove: impl Fn(String) + Copy + 'static,
) -> impl IntoView {
    let Conversation { id, title } = conversation;
    let id = StoredValue::new(id);
    let is_active = move || active.with(|active| *active == Some(id.get_value()));
    view! {
        <li class="session-item group" class:active=is_active>
            <a
                class="flex flex-1 min-w-0 items-center gap-2.5 text-[13px] font-medium"
                href=move || format!("#{}", id.get_value())
                aria-current=move || is_active().then_some("page")
            >
                <Icon name=icons::MESSAGE size=14 />
                <span class="truncate">{title.clone()}</span>
            </a>
            <button
                class="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-opacity p-1 rounded hover:bg-white/10 cursor-pointer"
                aria-label=format!("Delete conversation {title}")
                on:click=move |_| remove(id.get_value())
            >
                <Icon name=icons::TRASH size=12 />
            </button>
        </li>
    }
}
