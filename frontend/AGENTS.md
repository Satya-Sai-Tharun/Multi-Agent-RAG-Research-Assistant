<!-- BEGIN:nextjs-agent-rules -->
# This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` before writing any code. Heed deprecation notices.
<!-- END:nextjs-agent-rules -->

---

# Frontend — AGENTS.md

Scoped to `frontend/`. Inherits [`../AGENTS.md`](../AGENTS.md).

Next.js App Router · TypeScript · Tailwind · Zustand · SSE.

---

## State: server vs client

The current app stores conversations in `localStorage` via Zustand `persist`. That was right for a prototype and is wrong for a product: history is per-browser, unsynced across devices, unshareable, invisible to support, and destroyed when the user clears site data.

Target split:

| Kind | Where | Examples |
|---|---|---|
| **Server state** | TanStack Query → API | documents, conversations, messages, health |
| **Client state** | Zustand | sidebar open, composer draft, active filters, theme |
| **URL state** | route params | active conversation, selected document filter |

Rule of thumb: **if two devices should agree on it, it lives on the server.** `localStorage` becomes an offline cache, never the source of truth.

Conversation ID belongs in the URL. Users share links to conversations; that should work.

---

## Streaming

`lib/api.ts` hand-parses the SSE frame format. Keep that logic in exactly one place — a `useQueryStream` hook — and let components consume events, not bytes.

Required behaviour:

- **Abort on unmount.** Pass an `AbortSignal`; a stream outliving its component leaks and writes to dead state.
- **Reconnect with backoff** on transport failure, resuming from the last received token where possible.
- **Handle `error` frames**, not just `token` and `done`. The backend can emit `provider_timeout` mid-stream and the UI must say so rather than freeze mid-sentence.
- **Timeout guard.** If no token arrives for 30s, surface a retry affordance. An indefinite spinner is the worst possible failure mode — the user cannot tell broken from slow.
- **Optimistic user message**, then reconcile with the server's persisted message on completion.

---

## Components

`Chat.tsx` is 470 lines and does streaming, rendering, citations, sessions and animation. Split it:

```
components/chat/
├── ChatContainer.tsx      orchestration + hooks only
├── MessageList.tsx        virtualized
├── MessageBubble.tsx      markdown rendering
├── CitationPopover.tsx    source preview on hover/click
├── AgentTrace.tsx         planner→retriever→synth progress
└── Composer.tsx           input, doc filter, submit
```

Guidelines:

- Server Components by default; `"use client"` only where interactivity actually requires it.
- One responsibility per component. If you cannot name it without "and", split it.
- Colocate types with components; shared types in `lib/types.ts`.
- Never `any`. `unknown` plus a narrowing guard when the shape is genuinely unknown.

---

## Citations are the product

The citation UI is not a footnote feature — it is the reason to trust this over a chatbot.

- Every inline marker is interactive: hover previews the quoted span, click opens the source at the right page.
- Show the document name and page, not an opaque ID.
- Surface the groundedness verdict when it is low. **An answer flagged as weakly grounded must look different from a confident one.** Rendering both identically transfers the model's uncertainty onto the user without telling them.
- Never render a citation the user cannot open. A dead citation manufactures unearned trust.

---

## Errors and empty states

Every async surface needs four states designed, not three: **loading, empty, error, success.**

- Error boundary at the layout level; a render error must not blank the app.
- Actionable messages. "Ollama is not reachable — check that it's running on port 11434" beats "Something went wrong."
- Empty state teaches the next action: no documents → show the upload affordance, not a blank panel.
- Skeletons over spinners where the shape is predictable.

---

## Accessibility

Not optional, and cheap if done as you go.

- Streaming output goes in `aria-live="polite"` so screen readers announce it.
- Citations are `<button>`s, keyboard-reachable, with visible focus rings.
- Colour is never the sole carrier of meaning (status dots need text or shape too).
- Modals trap focus and restore it on close.
- Test one full flow with keyboard only, no mouse.

---

## Performance

- Virtualize message lists past ~50 messages.
- Memoize markdown rendering — re-parsing the full answer on every token is the default failure and it makes long answers stutter.
- `next/image` for everything; `next/font` to avoid layout shift.
- Code-split heavy dependencies (`framer-motion`, syntax highlighters).
- Budget: LCP < 2.5s, INP < 200ms.

---

## Testing

| Kind | Tool |
|---|---|
| Component | Vitest + Testing Library |
| E2E | Playwright |

- Test behaviour, not implementation. Query by role and label, not test IDs.
- Mock the API at the network boundary (MSW), including a scripted SSE stream.
- E2E covers the money path: upload → wait for ready → query → verify citation opens the source.
- Cover the failure paths: stream aborts mid-answer, upload rejected, backend down.

---

## Conventions

- `PascalCase` components, `camelCase` hooks prefixed `use`, `kebab-case` route segments.
- Tailwind utilities inline; extract a component when a pattern repeats three times.
- All API calls go through `lib/api.ts`. No bare `fetch` in components.
- `NEXT_PUBLIC_*` env vars are **public** — they ship in the bundle. Never put a secret behind that prefix.
