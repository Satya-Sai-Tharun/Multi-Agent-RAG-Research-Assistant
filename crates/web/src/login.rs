use leptos::{ev::SubmitEvent, html, prelude::*, task::spawn_local};

use crate::{
    api,
    icons::{self, Icon},
};

/// `setup` creates the owner account on a new server.
#[component]
pub fn Login(setup: bool, on_enter: impl Fn() + Copy + 'static) -> impl IntoView {
    let email = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    // `autofocus` works only for elements in the original page, not for ones added later.
    let first = NodeRef::<html::Input>::new();
    first.on_load(|input| {
        // Without focus the form still works, so a failure needs no message.
        let _ = input.focus();
    });
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match api::enter(setup, &email.get_untracked(), &password.get_untracked()).await {
                Ok(()) => on_enter(),
                Err(failure) => {
                    error.set(Some(failure.message));
                    busy.set(false);
                }
            }
        });
    };
    let label = "flex flex-col gap-1 text-[13px] text-[var(--text-secondary)]";
    view! {
        <main class="flex h-screen items-center justify-center px-4">
            <form class="glass-card w-full max-w-sm p-6 flex flex-col gap-4" on:submit=submit>
                <h1 class="text-lg font-bold flex items-center gap-3">
                    <Icon name=icons::BRAIN size=20 />
                    {if setup { "Create the owner account" } else { "Sign in" }}
                </h1>
                {setup.then(|| view! {
                    <p class="text-[13px] text-[var(--text-secondary)]">
                        "This server is new. The account you create now owns it, and sign-up closes afterwards."
                    </p>
                })}
                <label class=label>
                    "Email"
                    <input id="login-email" type="email" required node_ref=first
                        autocomplete="username" class="sidebar-input" bind:value=email />
                </label>
                <label class=label>
                    {if setup { "Password (at least 12 characters)" } else { "Password" }}
                    <input
                        id="login-password"
                        type="password"
                        required
                        minlength=setup.then_some("12")
                        autocomplete=if setup { "new-password" } else { "current-password" }
                        class="sidebar-input"
                        bind:value=password
                    />
                </label>
                {move || error.get().map(|message| view! {
                    <p role="alert" class="flex items-start gap-2 text-[13px] text-[var(--error)]">
                        <Icon name=icons::ALERT size=14 class="mt-0.5" />
                        {message}
                    </p>
                })}
                <button type="submit" class="btn-primary" disabled=busy>
                    {if setup { "Create account" } else { "Sign in" }}
                </button>
            </form>
        </main>
    }
}
