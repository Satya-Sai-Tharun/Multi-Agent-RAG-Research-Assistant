use leptos::{
    ev::{DragEvent, SubmitEvent},
    prelude::*,
    task::spawn_local,
};
use web_sys::{File, HtmlInputElement};

use crate::{
    api,
    icons::{self, Icon},
};

const ACCEPT: &str = ".pdf,.docx,.txt,.md,.markdown";

#[component]
pub fn Upload(on_added: impl Fn() + Copy + Send + Sync + 'static) -> impl IntoView {
    let from_web = RwSignal::new(false);
    let dragging = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let url = RwSignal::new(String::new());
    let result = RwSignal::new(None::<Result<(), String>>);

    let finish = move |outcome: Result<(), api::ApiError>| {
        busy.set(false);
        if outcome.is_ok() {
            url.set(String::new());
            on_added();
        }
        result.set(Some(outcome.map_err(|error| error.message)));
    };
    let add_file = move |file: Option<File>| {
        let Some(file) = file else { return };
        if busy.get_untracked() {
            return;
        }
        let name = file.name().to_lowercase();
        if !ACCEPT.split(',').any(|extension| name.ends_with(extension)) {
            result.set(Some(Err(
                "Only PDF, Word (.docx), text and Markdown files can be uploaded.".into(),
            )));
            return;
        }
        busy.set(true);
        result.set(None);
        spawn_local(async move { finish(api::upload(file).await) });
    };
    let add_url = move |event: SubmitEvent| {
        event.prevent_default();
        busy.set(true);
        result.set(None);
        spawn_local(async move { finish(api::add_url(url.get_untracked().trim()).await) });
    };
    let choose = move |event| {
        let input: HtmlInputElement = event_target(&event);
        add_file(input.files().and_then(|files| files.get(0)));
        // Otherwise choosing the same file again, after a failure, does nothing.
        input.set_value("");
    };
    let drop = move |event: DragEvent| {
        event.prevent_default();
        dragging.set(false);
        add_file(
            event
                .data_transfer()
                .and_then(|data| data.files())
                .and_then(|files| files.get(0)),
        );
    };
    let tab = move |web: bool, id, icon, text| {
        view! {
            <button
                id=id
                class="flex-1 flex items-center justify-center gap-1.5 py-1.5 text-[12px] font-medium rounded-[3px] cursor-pointer"
                class=(["bg-[var(--bg-card-high)]", "text-[var(--text-primary)]"], move || from_web.get() == web)
                class=("text-[var(--text-muted)]", move || from_web.get() != web)
                aria-pressed=move || (from_web.get() == web).to_string()
                on:click=move |_| from_web.set(web)
            >
                <Icon name=icon size=11 />
                {text}
            </button>
        }
    };

    view! {
        <section class="p-4 animate-in bg-[var(--bg-card)] border border-[var(--border-subtle)] rounded">
            <h2 class="flex items-center gap-2 mb-4 text-[11px] font-bold tracking-widest uppercase !text-[var(--text-muted)]">
                <Icon name=icons::UPLOAD size=13 />
                "Add Source"
            </h2>
            <div class="flex p-1 mb-4 gap-1 bg-[var(--bg-input)] rounded">
                {tab(false, "upload-mode-file", icons::FILE_TEXT, "Document")}
                {tab(true, "upload-mode-url", icons::LINK, "Web Link")}
            </div>
            <Show
                when=move || from_web.get()
                fallback=move || view! {
                    <label
                        class="drop-zone flex flex-col items-center gap-2 focus-within:border-[var(--accent-primary)]"
                        class:drag-over=dragging
                        on:dragover=move |event: DragEvent| {
                            event.prevent_default();
                            dragging.set(true);
                        }
                        on:dragleave=move |_| dragging.set(false)
                        on:drop=drop
                    >
                        <input id="file-upload-input" type="file" accept=ACCEPT class="sr-only" disabled=busy on:change=choose />
                        <Show when=move || busy.get() fallback=|| view! { <Icon name=icons::FILE_TEXT size=20 /> }>
                            <div class="spinner"></div>
                        </Show>
                        <span class="text-[13px] font-medium">
                            {move || if busy.get() { "Uploading" } else { "Drop a file here" }}
                        </span>
                        <span class="text-[11px] text-[var(--text-muted)]">"PDF, Word, text or Markdown (max 50 MB)"</span>
                    </label>
                }
            >
                <form class="flex flex-col gap-2" on:submit=add_url>
                    <input
                        id="url-upload-input"
                        type="url"
                        required
                        aria-label="Web address"
                        placeholder="https://example.com/article"
                        class="sidebar-input"
                        bind:value=url
                    />
                    <button id="url-upload-btn" type="submit" class="btn-primary" disabled=busy>"Add"</button>
                </form>
            </Show>
            {move || result.get().map(|result| match result {
                Ok(()) => view! {
                    <p role="status" class="mt-3 flex items-start gap-2 text-[12px] text-[var(--success)]">
                        <Icon name=icons::CHECK size=13 class="mt-0.5" />
                        "Added. You can ask about it once it is ready."
                    </p>
                }
                .into_any(),
                Err(message) => view! {
                    <p role="alert" class="mt-3 flex items-start gap-2 text-[12px] text-[var(--error)]">
                        <Icon name=icons::ALERT size=13 class="mt-0.5" />
                        {message}
                    </p>
                }
                .into_any(),
            })}
        </section>
    }
}
