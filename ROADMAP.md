# Roadmap

Status and exit criteria for the move to Rust. The reasoning and task detail are in [`AI_IMPLEMENTATION_PLAN.md`](./AI_IMPLEMENTATION_PLAN.md).

**Stages 1 to 4 are built:** server and web app are both Rust. **Stage 5 has one task open,** the wrong "not found". Two stage 0 tasks remain, both in GitHub settings or support.

A stage is finished when every exit criterion is met, not when its tasks are mostly done. Finish one before starting the next.

---

## Stage 0: Baseline

- [x] Purge `backend/.env`, `backend/uploads` and `backend/chroma_db` from `dev` and `main` (2026-12-22)
- [ ] **Ask GitHub Support to remove the old commits** still served through pull requests 1 to 3
- [x] Fix CI: ESLint back to 9, `trivy-action` pinned by commit, frontend image on Node 22
- [ ] Require CI checks on `dev` and `main` (GitHub branch settings)
- [x] Untrack the 36 committed `.pyc` files
- [x] Fix search after delete in the prototype, with a test
- [x] Apache-2.0 chosen and `LICENSE` added
- [x] PyMuPDF's AGPL terms no longer apply: Python is gone
- [x] Golden set: 50 questions, 10 unanswerable
- [x] Eval client and [recorded prototype results](./evals/README.md)

**Exit:** history purged; baseline numbers committed and repeatable.

## Stage 1: Foundation

- [x] Workspace, CI, config, errors, health routes
- [x] Migrations, database roles, row-level security (`documents`, `chunks`; later tables arrive with their stage)
- [x] `TenantTx`, `SystemDb`, `TenantContext`
- [x] First-run owner account, closed sign-up, sessions, `Origin` check

**Exit:** isolation tests pass for every tenant table, including raw SQL without a tenant filter; the server refuses to start with a role that can bypass RLS.

## Stage 2: Ingestion

- [x] **Gate:** PDF extractor chosen from [measured results](./evals/extraction.md): `pdf_oxide`
- [x] Upload, storage, job queue, worker
- [x] Extraction in a child process, chunking, embeddings
- [x] URL sources with SSRF protection
- [x] Failure reasons, retry, complete deletion

**Exit:** killing the worker mid-job loses nothing and creates no duplicate chunks; an unreadable file ends as `failed` with a reason; SSRF tests cover redirects and DNS rebinding.

## Stage 3: Query and cutover

- [x] Hybrid search, token budget, synthesis
- [x] Planner built, measured and [removed](./evals/README.md): no better answers for about twice the time
- [x] Verified citations, streaming, cancellation
- [x] Saved conversations and query traces
- [x] Next.js switched to the new API
- [x] `backend/` deleted; Docker image and Compose file for the Rust server

**Exit:** recall@k and abstention at least match the baseline with the same models; model and database outages produce errors, never "not found"; no Python remains.

## Stage 4: Leptos frontend

- [x] **Gate:** chat spike [passed](./AI_IMPLEMENTATION_PLAN.md#stage-4-leptos-frontend)
- [x] Port screens; conversation ID in the URL
- [x] [Browser test](./e2e/test.mjs): sign in, upload, ask, open the citation
- [x] `frontend/` deleted

**Exit:** the browser test passes; the same flow works by keyboard alone; one image serves UI and API.

## Stage 5: Answer quality

- [x] Grow the golden set to 100 or more questions: 140
- [ ] Find why long conversations sometimes get "not found" for answerable questions
- [x] Test chunk size, evidence threshold, and a planner on a larger corpus: [none helped](./evals/README.md)
- [x] Reranker, kept only if it helps: not kept
- [x] Verifier, kept only if it catches unsupported claims: not kept, it rejects half the correct ones
- [x] More formats: TXT, Markdown and DOCX

**Exit:** each shipped change has committed before-and-after results.

## Stage 6: Operate

- [ ] Install, TLS and upgrade guide for self-hosters
- [ ] Versioned releases with published images
- [ ] Rate limits and quotas
- [ ] Audit log, data export, erasure
- [ ] Backups with a tested restore
- [ ] Load test with a documented breaking point
- [ ] Alerts and runbooks

**Exit:** someone new installs it from the guide alone; an upgrade from the previous release succeeds; a restore has been performed; a bad answer can be explained from its trace; erasure is proven by a test.

---

## Deferred

| Item | Until |
|---|---|
| Redis | Postgres is measured as the bottleneck |
| HNSW index | Exact search exceeds its latency budget for a real tenant |
| OpenTelemetry | There is more than one service to correlate |
| Collections, shared workspaces, invitations | Single-user flow is in use |
| OCR, images, tables as images | The text pipeline meets its targets |
| GraphRAG, fine-tuning | Reranking has been measured and is not enough |
| Hosted service, billing | Not planned; the project is self-hosted |
| Web search | Not planned; it weakens the grounding promise |
| Plugins, GraphQL, mobile apps | Not planned |

---

## Principles

1. **Measure, then change.** An unmeasured retrieval change is a guess.
2. **Security is not a later stage.** Tenancy comes before any feature that stores data.
3. **Delete as you go.** Two live systems is the failure mode of every rewrite.
4. **Gates can say no.** Falling back is a valid result.
