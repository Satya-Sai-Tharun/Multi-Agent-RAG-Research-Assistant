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
- Stage 3 work: login form, new endpoints, and the new stream events in `lib/api.ts`

No redesign, new state library, or component split. That effort belongs in `crates/web`.

## Map

| File | Role |
|---|---|
| `lib/api.ts` | All API calls and the stream parser |
| `lib/store.ts` | Zustand store; chats are saved in `localStorage` |
| `components/Chat.tsx` | Conversation, streaming, citations |
| `components/Upload.tsx`, `DocumentManager.tsx` | Adding and listing documents |
| `app/globals.css` | Design tokens; reused by the Rust app |

## Known defects

- History sent with a follow-up omits the latest assistant answer (`slice(-7, -1)` in `Chat.tsx`).
- A stream that closes without `done` leaves the chat loading. There is no cancel or timeout.
- Upload reports "Ingested 0 chunks successfully", because ingestion has only just started.
- ESLint stays on version 9: `eslint-plugin-react` does not support 10 and crashes.
- `NEXT_PUBLIC_API_URL` is fixed at build time, so setting it in `docker-compose.yml` has no effect.
- `axios`, `eventsource-parser` and the Radix packages are unused.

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
