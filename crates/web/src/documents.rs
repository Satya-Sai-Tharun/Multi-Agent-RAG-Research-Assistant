use std::time::Duration;

use leptos::{prelude::*, task::spawn_local};

use crate::{
    api::{self, Document, DocumentStatus},
    icons::{self, Icon},
};

/// What went wrong and what to do about it.
fn explain(code: &str) -> &'static str {
    match code {
        "password_protected" => "This PDF needs a password. Remove it and upload the file again.",
        "no_text_found" => "No text found. Scanned pages need text recognition (OCR) first.",
        "unreadable_file" => "The file is damaged, or a text file is not saved as UTF-8.",
        "extraction_timed_out" => "Reading this file took too long.",
        "too_much_text" => "This file holds too much text.",
        "too_large" => "The page is larger than 50 MB.",
        "model_unavailable" => "The model server could not be reached. Start it, then retry.",
        "model_rejected" => {
            "The model server refused. Check that the embedding model is installed."
        }
        "url_blocked" => "This address is on a private network and is blocked.",
        "url_not_found" => "The page was not found.",
        "url_invalid" => "This is not a valid web address.",
        "url_unreachable" => "The site could not be reached.",
        "url_too_many_redirects" => "The site redirects too many times.",
        "unsupported_type" => "Only PDFs, Word files, web pages and plain text are supported.",
        _ => "Something went wrong on the server.",
    }
}

fn is_waiting(document: &Document) -> bool {
    matches!(
        document.status,
        DocumentStatus::Pending | DocumentStatus::Processing
    )
}

/// `uploads` changes after each upload; `ready` receives how many documents can be searched.
#[component]
pub fn Documents(uploads: Signal<u32>, ready: WriteSignal<usize>) -> impl IntoView {
    let documents = RwSignal::new(Vec::<Document>::new());
    let error = RwSignal::new(None::<String>);
    let refresh = move || async move {
        let latest = api::documents().await;
        if documents.is_disposed() {
            return;
        }
        match latest {
            Ok(list) => {
                ready.set(
                    list.iter()
                        .filter(|d| d.status == DocumentStatus::Ready)
                        .count(),
                );
                documents.set(list);
                error.set(None);
            }
            Err(failure) => error.set(Some(failure.message)),
        }
    };
    Effect::new(move || {
        uploads.track();
        spawn_local(refresh());
    });
    // Ask again only while the worker still has something to do.
    let poll = move || {
        if documents.with_untracked(|list| list.iter().any(is_waiting)) {
            spawn_local(refresh());
        }
    };
    if let Ok(timer) = set_interval_with_handle(poll, Duration::from_secs(2)) {
        on_cleanup(move || timer.clear());
    }
    let remove = move |id: String| {
        spawn_local(async move {
            match api::delete_document(&id).await {
                Ok(()) => refresh().await,
                Err(failure) => error.set(Some(failure.message)),
            }
        });
    };
    let retry = move |id: String| {
        spawn_local(async move {
            match api::retry_document(&id).await {
                Ok(()) => refresh().await,
                Err(failure) => error.set(Some(failure.message)),
            }
        });
    };

    view! {
        <section class="glass-card p-5 flex flex-col gap-4 animate-in">
            <h2 class="text-sm flex items-center gap-2 tracking-wide uppercase">
                <Icon name=icons::DATABASE size=14 class="text-[var(--accent-primary)]" />
                "Knowledge Base"
                <span class="badge badge-info ml-auto">{move || documents.with(Vec::len)}</span>
            </h2>
            {move || error.get().map(|message| view! {
                <p role="alert" class="text-xs text-[var(--error)]">{message}</p>
            })}
            <Show
                when=move || documents.with(|list| !list.is_empty())
                fallback=|| view! {
                    <p class="py-8 px-4 text-center text-xs text-[var(--text-muted)] border border-dashed border-[var(--border-subtle)] rounded-xl">
                        "No sources yet. Add a document to ask about it."
                    </p>
                }
            >
                <ul class="space-y-2.5 max-h-72 overflow-y-auto pr-1 pb-1">
                    // Keyed by status as well, so an item is drawn again when it changes.
                    <For
                        each=move || documents.get()
                        key=|document| (document.id.clone(), document.status as u8)
                        let:document
                    >
                        <DocumentItem document remove retry />
                    </For>
                </ul>
            </Show>
        </section>
    }
}

#[component]
fn DocumentItem(
    document: Document,
    remove: impl Fn(String) + Copy + 'static,
    retry: impl Fn(String) + Copy + 'static,
) -> impl IntoView {
    let id = StoredValue::new(document.id);
    let label = "text-[11px] font-medium px-1.5 py-0.5 rounded tracking-wider inline-flex items-center gap-1 uppercase";
    let status = match document.status {
        DocumentStatus::Pending | DocumentStatus::Processing => view! {
            <span class=format!("{label} text-[var(--accent-primary)] bg-[rgba(46,91,255,0.1)]")>
                <Icon name=icons::LOADER size=10 class="animate-spin" />
                {if document.status == DocumentStatus::Pending { "Waiting" } else { "Processing" }}
            </span>
        }
        .into_any(),
        DocumentStatus::Ready => view! {
            <span class=format!("{label} text-[var(--success)] bg-[rgba(52,211,153,0.1)]")>
                {match document.page_count {
                    Some(1) => "1 page".to_owned(),
                    Some(pages) => format!("{pages} pages"),
                    None => "Ready".to_owned(),
                }}
            </span>
        }
        .into_any(),
        DocumentStatus::Failed => view! {
            <button
                class=format!("{label} text-[var(--error)] bg-[rgba(255,180,171,0.1)] cursor-pointer")
                on:click=move |_| retry(id.get_value())
            >
                <Icon name=icons::RETRY size=10 />
                "Failed, retry"
            </button>
            <p class="text-[11px] mt-1 text-[var(--text-muted)]">
                {explain(document.error_code.as_deref().unwrap_or_default())}
            </p>
        }
        .into_any(),
    };
    let icon = if document.source_url.is_some() {
        icons::EXTERNAL
    } else {
        icons::FILE_CHECK
    };
    view! {
        <li class="flex items-start gap-3 p-3.5 rounded-xl border border-[var(--border-subtle)] hover:border-[var(--border-medium)] group">
            <Icon name=icon size=16 class="mt-0.5 text-[var(--accent-primary)]" />
            <div class="flex-1 min-w-0">
                <p class="text-[13px] font-medium truncate mb-1" title=document.name.clone()>{document.name.clone()}</p>
                {status}
            </div>
            <button
                class="btn-danger opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
                aria-label=format!("Delete document {}", document.name)
                on:click=move |_| remove(id.get_value())
            >
                <Icon name=icons::TRASH size=14 />
            </button>
        </li>
    }
}
