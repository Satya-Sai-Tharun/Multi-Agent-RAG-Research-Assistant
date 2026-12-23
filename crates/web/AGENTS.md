# Web app

Scoped to `crates/web`. Inherits [`../../AGENTS.md`](../../AGENTS.md).

Leptos, rendered in the browser. `trunk build` makes a folder of files that `rag serve` hands out.

| File | Role |
|---|---|
| `src/main.rs` | Sign-in state, sidebar, which conversation is open |
| `src/api.rs` | All calls to the server, and the stream of an answer |
| `src/chat.rs` | Questions, answers, citations |
| `src/markdown.rs` | Model output to HTML |
| `src/upload.rs`, `src/documents.rs`, `src/status_bar.rs`, `src/login.rs` | One part of the page each |
| `style.css` | Design tokens and shared classes; Tailwind fills in the rest |

## Rules

- **Model output reaches the page only through `markdown::render`.** It drops raw HTML, images and script links. Do not use `inner_html` for anything else but the icons.
- **No inline styles or scripts and no other hosts.** The content security policy in `crates/server/src/api/web.rs` blocks them. The browser test fails if anything is blocked.
- **Do not redraw an answer for every token.** Finished paragraphs keep their own signal and are never rendered again.
- After an `await`, the component may be gone. Check `is_disposed()` before you use its signals: reading a disposed signal stops the whole app.
- Everything works by keyboard. An icon-only button needs an `aria-label`. Announce an answer once, not per token.
- Errors say what happened and what to do next. Never show one as an empty list.
- `autofocus` has no effect on elements added later; call `focus()`.
- Leptos stays on 0.8 until 0.9 is released.
