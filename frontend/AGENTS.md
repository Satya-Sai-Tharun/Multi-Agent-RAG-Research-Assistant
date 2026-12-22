<!-- BEGIN:nextjs-agent-rules -->
# This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` before writing any code. Heed deprecation notices.
<!-- END:nextjs-agent-rules -->

---

# Frontend (Next.js): maintenance only

Scoped to `frontend/`. Inherits [`../AGENTS.md`](../AGENTS.md).

This app is the client until the Leptos version replaces it in [stage 4](../ROADMAP.md). If Leptos fails its gate, this app stays and this guide gets expanded.

## Allowed changes

- Bug and security fixes
- What a change in the server API needs

No redesign, new state library, or component split. That effort belongs in `crates/web`.

## Map

| File | Role |
|---|---|
| `next.config.js` | Forwards `/api` to the Rust server, so the browser sees one origin |
| `lib/api.ts` | All API calls and the stream parser |
| `app/page.tsx`, `components/Login.tsx` | Sign-in, sidebar, choice of conversation |
| `components/Chat.tsx` | Conversation, streaming, citations |
| `components/Upload.tsx`, `DocumentManager.tsx` | Adding and listing documents |
| `app/globals.css` | Design tokens; reused by the Rust app |

## Known limits

- The conversation ID is not in the URL, so a reload opens a new chat. The conversation stays in the list.
- Answers are shown as plain text; Markdown is not rendered.
- There is no browser test in the repository.
- ESLint stays on version 9: `eslint-plugin-react` does not support 10 and crashes.
- `experimental.proxyClientMaxBodySize` in `next.config.js` must stay above the server's 50 MB upload limit, or larger uploads are cut off.

## Rules

- No bare `fetch` in components; use `lib/api.ts`.
- No `any`.
- `NEXT_PUBLIC_*` values are visible to everyone. Never put a secret in one.
- Do not render model output as raw HTML.

## Requirements for the Leptos app

These are product requirements, whichever framework serves them:

- **Citations are buttons** that open the document at the right page. Never show one that cannot be opened.
- **Weakly supported answers look different** from well-supported ones, and not by colour alone.
- **Every view has four states:** loading, empty, error, success. Errors say what to do next.
- **Streams** can be cancelled, stop on navigation, and offer a retry when they stall.
- **Rendering stays cheap:** do not re-parse the whole answer for every token.
- **Accessible:** full keyboard use, visible focus, and completed answers announced to screen readers rather than every token.
- **Conversation ID in the URL.** Nothing important lives only in the browser.
