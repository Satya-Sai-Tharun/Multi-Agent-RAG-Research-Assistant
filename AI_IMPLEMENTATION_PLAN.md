# Implementation Plan: Python and TypeScript to Rust

How the system in [`ARCHITECTURE.md`](./ARCHITECTURE.md) gets built and the old one removed. Progress is tracked in [`ROADMAP.md`](./ROADMAP.md).

This replaces the earlier plan in this file, which called for ChromaDB + FAISS, GraphQL, Celery, spaCy and multi-modal input. It contradicted the architecture and is available in git history.

---

## 1. Scope

| Today | Becomes |
|---|---|
| Python backend, `backend/` | `crates/server` |
| TypeScript/Next.js frontend, `frontend/` (there is no Python in it) | `crates/web` |
| Types duplicated in `schemas.py` and `api.ts` | `crates/api-types` |

**What Rust will and will not fix.** Most of the limitations in ARCHITECTURE.md §1 are design faults and would survive a line-by-line translation. The rewrite fixes them because it changes the design. Answer latency is mostly model time and will improve through fewer planner calls and parallel search, not through the language.

**Main costs:** two unfamiliar stacks if the team is new to Rust, slower builds, a smaller UI ecosystem, and weaker PDF tooling than Python's. Stages 2 and 4 therefore begin with a gate that can change the plan.

---

## 2. Approach

| Option | Verdict |
|---|---|
| **A. Build Rust beside the prototype, then cut over** | **Chosen** |
| B. Replace route by route behind a proxy | Rejected. The prototype keeps its state in process memory and a pickle file, so two backends cannot share it. |
| C. Finish the Python `app/` tree, then port it | Rejected. Tenancy, storage and the queue would all be written twice. |

There are no production users (confirmed 2026-12-22), so the cutover in stage 3 is a plain switch with no rollout plan.

Rules during migration:

- Python is **frozen**. The only allowed changes are those needed to measure it or to stop data loss.
- The scaffold in `backend/app/` is not completed. Its ideas (typed errors, boot-time config checks, component scores) carry over; its code does not.
- Next.js stays as the client until stage 4. It is also the fallback if Leptos fails its gate.
- Each stage deletes what it replaces, in the same stage.

---

## 3. Crates

Stable versions checked on crates.io on 2026-12-22. Pin exact versions in `Cargo.lock` and re-check when starting.

| Need | Python today | Rust | Version | Note |
|---|---|---|---|---|
| HTTP, SSE | FastAPI, sse-starlette | `axum`, `tower-http` | 0.8.9 | |
| Runtime | asyncio | `tokio` | 1.55 | |
| Database | none | `sqlx` | 0.9.1 | Queries checked at compile time; commit `.sqlx/` so CI builds offline |
| Vectors | NumPy + pickle | `pgvector` | 0.4.2 | Confirm it supports the chosen sqlx version first |
| HTTP client | httpx, requests | `reqwest` | 0.13.5 | |
| Settings | pydantic-settings | `serde` + env | — | Validate at boot |
| Errors | exceptions | `thiserror` | 2.0 | |
| Passwords | none | `argon2` | 0.6.0 | |
| Object storage | local files | `object_store` | 0.14.3 | Local disk and S3 through one API |
| Chunking | langchain-text-splitters | `text-splitter` | 0.33.6 | Token-aware; Markdown-aware |
| HTML | BeautifulSoup | `scraper` | 0.29 | |
| PDF | PyMuPDF | `pdf_oxide` | 0.3.78 | Chosen by gate 2 |
| Reranker | none | `fastembed` | 8.0.0 | Stage 5 only. Depends on `ort`, which has only pre-releases |
| UI | React, Zustand | `leptos` | 0.8.23 | 0.9 is a release candidate; do not start on it |
| Markdown | none | `pulldown-cmark`, `ammonia` | 0.13, 4.2 | Render, then sanitize |
| Integration tests | none | `testcontainers` | 0.29 | |

**No LLM or agent framework.** `rig-core` and `genai` are active, but the need is two endpoints, `/v1/chat/completions` and `/v1/embeddings`. That is one small client on `reqwest`.

---

## 4. Stages

Each stage ends with something that runs.

### Stage 0: Baseline

You cannot show that a rewrite is not a regression without measuring the original.

1. Done: purge git history. GitHub Support still has to remove the old pull request commits.
2. Untrack the 36 `.pyc` files.
3. Done: fix the delete-then-search crash in the prototype, with a test.
4. Build `evals/`: public or synthetic documents, never user files. Start with 50 questions: single-page facts, multi-part questions, follow-ups, and at least 10 the documents cannot answer. Each line holds the question, the expected document and pages, and whether it is answerable.
5. Write the eval client as the first Rust code. It calls HTTP, so it scores both systems.
6. Record the prototype's results in `evals/results/`, with model names and hardware.

### Stage 1: Foundation

1. Workspace, lints, CI, `rag serve` with health routes, config that refuses unsafe production values.
2. Migrations; separate owner, application and system database roles; RLS.
3. `TenantTx`, `SystemDb`, `TenantContext`.
4. First-run owner account, sign-up closed by default, login, logout, sessions, `Origin` check.
5. Isolation tests: for every tenant table, tenant B cannot read, update, delete or insert as tenant A, **including through raw SQL that omits the filter**. That last case proves RLS works on its own.

### Stage 2: Ingestion

**Gate 2, PDF extraction.** Passed on 2026-12-23 with `pdf_oxide`; see [`evals/extraction.md`](./evals/extraction.md). The plan was: before writing the pipeline, run both candidates and PyMuPDF over about 30 varied PDFs: multi-column, tables, scanned, malformed, non-Latin.

- Compare text similarity per page, reading order, page numbers, crashes and time.
- `pdfium-render` wraps Google's PDFium: mature, but a native library to ship. `pdf_oxide` is pure Rust and MIT-licensed, but its published benchmarks are its own.
- **Fails if** neither preserves the text needed to answer golden-set questions. Fallback: call an external extractor such as Poppler's `pdftotext` from the child process, after checking its licence.

Then: upload, job queue, worker with leases, extraction in a child process, chunking, embeddings, status and retry, deletion that also removes the stored file, and guarded URL fetching.

### Stage 3: Query and cutover

1. Chat client with streaming, timeouts and retries on transient errors only.
2. Planner in one structured call, falling back to the raw question.
3. Hybrid search with RRF; parallel sub-queries; token budget.
4. Synthesis with `[n]` markers, citation resolution, cancellation on disconnect.
5. Conversations, messages and traces saved.
6. Point Next.js at the new API: add a login form, update `lib/api.ts`, serve it from the same origin through a dev proxy.
7. Run the golden set. **Cut over only if** recall@5, answer accuracy and abstention meet the bar in [`evals/README.md`](./evals/README.md) with the same models.
8. Delete `backend/`, its CI jobs and its compose service.

Existing data is not converted. The registry is lost on every restart anyway, and embeddings must be regenerated for the new chunks and prefixes. Re-upload the original files.

### Stage 4: Leptos frontend

**Gate 4, spike.** Build only the chat screen: stream a long answer, render Markdown, open a citation, cancel midway.

- **Pass if** typing and scrolling stay smooth during streaming, keyboard and screen-reader use work, and the compressed download is acceptable. Record the size next to the current Next.js build.
- **If it fails,** keep Next.js and stop here. The backend is unaffected, because both clients use the same API.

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

## 5. API mapping

| Prototype | Rust | Change |
|---|---|---|
| `GET /api/health` | `GET /health/live`, `/health/ready`, `GET /api/v1/models/status` | Split; no longer exposes chunk totals publicly |
| `POST /api/upload` | `POST /api/v1/documents` | 202 with document ID |
| `POST /api/upload/url` | `POST /api/v1/documents/url` | SSRF-guarded |
| `POST /api/process/{id}` | `POST /api/v1/documents/{id}/retry` | Actually re-ingests |
| `GET /api/documents` | `GET /api/v1/documents` | Paginated |
| `GET /api/documents/{id}/status` | `GET /api/v1/documents/{id}` | Includes failure reason |
| `DELETE /api/documents/{id}` | same path under `/api/v1` | Also deletes the file |
| `POST /api/query` | `POST /api/v1/conversations/{id}/messages` | SSE; history comes from the server, not the client |
| none | `/api/v1/auth/*`, `/api/v1/conversations` | New |

---

## 6. Risks

| Risk | Early signal | Response |
|---|---|---|
| PDF text is worse than PyMuPDF's | Gate 2 | Fallback extractor |
| Leptos slows UI work | Gate 4 | Keep Next.js |
| Rewrite stalls with two systems alive | A stage ends without deleting anything | Stop new work until the deletion happens |
| Quality drops unnoticed | Golden set | Cutover is blocked |
| Prompts tuned for one model fail on another | Eval run per supported model | Publish results per model |
| Rust learning curve | Stage 1 drags | Keep code plain: owned data, few generics, no macros of our own |

There are no time estimates here. The previous ones had no measured basis; stage 1 will provide the first real data.

---

## 7. First tasks

1. Ask GitHub Support to remove the old pull request commits.
2. Done: licence, search-after-delete fix, bytecode untracked, golden set, baseline, workspace.
3. Done: stages 1 and 2. Next is stage 3. Prerequisites: Rust 1.94 or newer (required by sqlx 0.9.1), Docker, and for stage 4 `rustup target add wasm32-unknown-unknown` and `cargo install trunk`.

---

## 8. Licence

Decided 2026-12-22: **Apache-2.0**. This section is engineering advice, not legal advice.

| Option | Effect |
|---|---|
| **Apache-2.0 (chosen)** | Anyone may use, modify and sell it. Includes a patent grant, which MIT lacks. |
| MIT | Similar and shorter, without the patent grant |
| AGPL-3.0 | Anyone offering a modified version over a network must offer users its source. Prevents closed hosted forks, but some companies refuse to use it. |

Apache-2.0 suits a self-hosted tool that should be easy to adopt.

**PyMuPDF:** our own source can be Apache-2.0 today, since that licence is compatible with AGPL-3.0. But the Python version distributed together with PyMuPDF, such as a Docker image, must meet AGPL terms. This ends when `backend/` is deleted in stage 3, provided the chosen PDF extractor is permissively licensed. `cargo deny` enforces the choice from then on.
