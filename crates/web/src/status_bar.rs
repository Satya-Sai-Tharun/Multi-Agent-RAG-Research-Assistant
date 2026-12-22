use std::time::Duration;

use leptos::{prelude::*, task::spawn_local};

use crate::{
    api::{self, Status},
    icons::{self, Icon},
};

#[component]
pub fn StatusBar() -> impl IntoView {
    // None: not asked yet. An error keeps no old status, which could be wrong by now.
    let status = RwSignal::new(None::<Result<Status, ()>>);
    let refresh = move || {
        spawn_local(async move {
            let latest = api::status().await.map_err(drop);
            status.try_set(Some(latest));
        });
    };
    refresh();
    if let Ok(timer) = set_interval_with_handle(refresh, Duration::from_secs(30)) {
        on_cleanup(move || timer.clear());
    }
    let state = move || {
        let (text, good) = match status.get() {
            None => ("Checking", false),
            Some(Err(())) => ("Server not reachable", false),
            Some(Ok(status)) if status.reachable => ("Model ready", true),
            Some(Ok(_)) => ("Model not reachable", false),
        };
        let (icon, color) = if good {
            (icons::CHECK, "text-[var(--success)]")
        } else {
            (icons::CROSS, "text-[var(--error)]")
        };
        view! { <span class="flex items-center gap-1.5"><Icon name=icon size=11 class=color />{text}</span> }
    };
    view! {
        <div class="flex items-center gap-3 text-[11px] font-medium whitespace-nowrap text-[var(--text-muted)]">
            {state}
            {move || status.get().and_then(Result::ok).map(|status| {
                // Privacy depends on this, so it is always visible.
                let (icon, text, title, color) = if status.local {
                    (icons::DISK, "Local", "Questions and documents stay on your network.", "")
                } else {
                    (
                        icons::CLOUD,
                        "Hosted: excerpts leave your network",
                        "Questions and excerpts of your documents are sent to this model's provider.",
                        "text-[var(--warning)]",
                    )
                };
                view! {
                    <span class="flex items-center gap-1.5" title=status.model.clone()>
                        <Icon name=icons::BRAIN size=12 />
                        <span class="truncate max-w-[160px]">{status.model.clone()}</span>
                    </span>
                    <span class=format!("flex items-center gap-1.5 {color}") title=title>
                        <Icon name=icon size=12 />
                        {text}
                    </span>
                }
            })}
        </div>
    }
}
