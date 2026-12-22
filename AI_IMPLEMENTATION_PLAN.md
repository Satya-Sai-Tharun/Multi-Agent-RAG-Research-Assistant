# Implementation Plan: Python and TypeScript to Rust

How the system in [`ARCHITECTURE.md`](./ARCHITECTURE.md) gets built and the old one removed. Progress is tracked in [`ROADMAP.md`](./ROADMAP.md).

This replaces the earlier plan in this file, which called for ChromaDB + FAISS, GraphQL, Celery, spaCy and multi-modal input. It contradicted the architecture and is available in git history.

---

## 1. Scope

| Was | Becomes | State |
|---|---|---|
| Python backend | `crates/server` | Done |
| TypeScript/Next.js frontend, `frontend/` | `crates/web` | Stage 4, starts with a gate |
| Types duplicated in Python and TypeScript | `crates/api-types` | Stage 4 |

**What Rust will and will not fix.** Most of the prototype's faults were design faults and would have survived a line-by-line translation. The rewrite fixes them because it changes the design. Answer latency is mostly model time: it fell because each question now needs one chat call instead of several, not because of the language.

**Main costs:** two unfamiliar stacks if the team is new to Rust, slower builds, a smaller UI ecosystem, and weaker PDF tooling than Python's. Stage 4 therefore begins with a gate that can change the plan, as stage 2 did.

---

## 2. Approach

| Option | Verdict |
|---|---|
| **A. Build Rust beside the prototype, then cut over** | **Chosen** |
| B. Replace route by route behind a proxy | Rejected. The prototype keeps its state in process memory and a pickle file, so two backends cannot share it. |
| C. Finish the Python `app/` tree, then port it | Rejected. Tenancy, storage and the queue would all be written twice. |

There were no production users (confirmed 2026-12-22), so the cutover in stage 3 was a plain switch.

Rules during migration:

- Next.js stays as the client until stage 4. It is also the fallback if Leptos fails its gate.
- Each stage deletes what it replaces, in the same stage.

---

## 3. Crates

`Cargo.toml` and `Cargo.lock` list what is used. Choices that differ from the first plan:

| Need | Planned | Used | Why |
|---|---|---|---|
| Vectors | `pgvector` crate | Casts in SQL | Two queries need them |
| Files | `object_store` | `tokio::fs` | Local disk is the only store so far |
| Chunking | `text-splitter` | Own code | Pages and headings must stay with each chunk |
| HTML | `scraper` | `html2text` | Only readable text is needed |
| Integration tests | `testcontainers` | `sqlx::test` and one Postgres | A database per test without starting containers |
| PDF | gate 2 | `pdf_oxide` | [Measured](./evals/extraction.md) |

For later stages, versions as of 2026-12-22: `leptos` 0.8.23 (0.9 is a release candidate; do not start on it), `pulldown-cmark` 0.13 and `ammonia` 4.2 for Markdown, `fastembed` 8.0.0 for a reranker (depends on `ort`, which has only pre-releases).

**No LLM or agent framework.** The need is two endpoints, `/v1/chat/completions` and `/v1/embeddings`. That is one small client on `reqwest`.

---

## 4. Stages

Each stage ends with something that runs.

### Stages 0 to 3: done

Baseline, foundation, ingestion, then query and cutover. The tasks are in the [roadmap](./ROADMAP.md), the results in [`evals/`](./evals/README.md), and the earlier task lists in git history. What differs from the plan:

- **No planner.** It was built, measured and removed.
- **Routes have no `/v1`.** The web app is the only client and ships together with the server. Add a version when someone else depends on the API.
- **No evidence threshold or second search yet.** They are measured in stage 5.
- Existing prototype data was not converted. Upload the original files again.

### Stage 4: Leptos frontend

**Gate 4, spike: passed on 2026-12-23.** The chat screen alone was built in Leptos and compared with the Next.js app: same server, a stub model that streams 20 paragraphs, Chromium with the CPU slowed 4 times, three answers in one conversation.

| | Leptos spike | Next.js app |
|---|---|---|
| Download, brotli | 146 KB | 164 KB |
| Usable after | 416 ms | 842 ms |
| Main thread busy while streaming | 31 to 56% | 94 to 98% |
| Frame gap, p95 / worst | 19 / 65 ms | 29 to 48 / 217 ms |

Typing during a stream, stopping by keyboard, opening a citation and one announcement per answer for screen readers all worked; no real screen reader was used. Markdown is rendered without raw HTML or images.

Read it with care: the spike has one screen and the Next.js app has all of them, so the size will grow. Much of the Next.js cost is that it renders every message again for each token, which could be fixed there too.

Then port in this order:

| From | To | Change |
|---|---|---|
| `lib/api.ts` | `api-types` + `web/src/api.rs` | One stream reader, with cancel and timeout |
| `lib/store.ts` | server data + signals | No chat history in `localStorage` |
| `StatusBar.tsx` | `status_bar.rs` | Shows local or hosted model |
| `Upload.tsx`, `DocumentManager.tsx` | `documents/` | Failure reasons, retry |
| `Chat.tsx` | `chat/` | Split into list, message, composer, citation, progress |
| `page.tsx` | routes | Conversation ID in the URL |
| `globals.css` | reused | Keep the design; this is a port, not a redesign |

A browser test covers sign in → upload → ask → open the citation. Then delete `frontend/`.

### Stage 5: Answer quality

One change at a time, each with before-and-after results: chunk size, embedding prefixes, evidence threshold, reranker, verifier. Remove whatever does not help.

### Stage 6: Operate

Written for people running their own copy: install and upgrade guide, TLS setup, backups with a tested restore, quotas, audit log, export and erasure, load test, and versioned releases with published images.

---

## 5. API

| Method and path | Purpose |
|---|---|
| `GET /health/live`, `GET /health/ready` | Process and database checks |
| `GET`, `POST /api/setup` | Is an owner needed; create it |
| `POST /api/login`, `POST /api/logout`, `GET /api/me` | Session |
| `GET /api/status` | Model name, whether it is local, whether it answers |
| `GET /api/documents`, `POST /api/documents?name=` | List; upload a PDF as the request body |
| `POST /api/documents/url` | Add a web page, PDF or text file by address |
| `GET`, `DELETE /api/documents/{id}` | Status with failure reason; delete everything |
| `POST /api/documents/{id}/retry`, `GET /api/documents/{id}/file` | Ingest again; the original PDF |
| `POST /api/ask` | Ask; answers as a [stream](./ARCHITECTURE.md#streaming-contract) |
| `GET /api/conversations`, `GET`, `DELETE /api/conversations/{id}` | Saved conversations |
| `GET /api/messages/{id}/trace` | How an answer came about |

---

## 6. Risks

| Risk | Early signal | Response |
|---|---|---|
| Leptos slows UI work | Gate 4 | Keep Next.js |
| Rewrite stalls with two systems alive | A stage ends without deleting anything | Stop new work until the deletion happens |
| Quality drops unnoticed | Golden set | The change is not merged |
| Prompts tuned for one model fail on another | Eval run per supported model | Publish results per model |

---

## 7. Next tasks

1. Ask GitHub Support to remove the old pull request commits.
2. Stage 4, gate 4. Needs `rustup target add wasm32-unknown-unknown` and `cargo install trunk`.

---

## 8. Licence

Decided 2026-12-22: **Apache-2.0**. This section is engineering advice, not legal advice.

| Option | Effect |
|---|---|
| **Apache-2.0 (chosen)** | Anyone may use, modify and sell it. Includes a patent grant, which MIT lacks. |
| MIT | Similar and shorter, without the patent grant |
| AGPL-3.0 | Anyone offering a modified version over a network must offer users its source. Prevents closed hosted forks, but some companies refuse to use it. |

Apache-2.0 suits a self-hosted tool that should be easy to adopt.

PyMuPDF, which is AGPL-3.0 or commercial, left with the Python code. `cargo deny` in CI checks that every Rust dependency has a permissive licence.
