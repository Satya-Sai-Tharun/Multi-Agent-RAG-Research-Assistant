# Roadmap

Experiment → product. Phases are ordered by dependency, not by appeal.

Each phase has **exit criteria**: objective conditions, not "feels done." A phase is complete when every box is checked. Do not start the next one early — the ordering exists because later phases assume earlier invariants hold.

Timeboxes assume one full-time engineer and are estimates, not commitments.

---

## Phase 0 — Stop the bleeding
**~3 days · blocking everything**

Nothing else matters until these are done.

- [ ] **Purge git history.** `.env` and three résumé PDFs are untracked now (done) but remain in every clone. `git filter-repo --path backend/.env --path backend/uploads --path backend/chroma_db --invert-paths`, force-push, notify anyone who cloned. **Deliberately not run yet** — a force-push breaks every existing clone and needs an explicit go-ahead, not something to do silently from a checklist. Still the one open item blocking this phase's exit criteria.
- [x] **Rotate everything that appeared in the committed `.env`.** Checked every historical version (`git log --all -- backend/.env`): none ever held an API key or credential, only `OLLAMA_BASE_URL` (a LAN IP), model names, and chunk-size config. Nothing to rotate. The three résumé PDFs are the real exposure here — PII, not secrets — and purging history is what actually removes them.
- [x] **Fix the test suite.** `TestTextSplitter` imported a `TextSplitter` class that no longer exists — `agents/ingestion.py` now configures langchain's `RecursiveCharacterTextSplitter` directly. Rewrote both tests against the same splitter. `pytest tests/test_agents.py` — 8 of 8 passing.
- [x] Add `.env.example`; make `Settings` fail at boot on production misconfiguration.
- [x] Pin Python to 3.12; multi-stage Dockerfile, non-root user, `HEALTHCHECK`. Not docker-build-tested (no Docker in the environment this was built in) — CI's new `trivy` job builds it on every push, which is the first real verification.
- [x] Remove the unused `ollama` dependency; split dev requirements into `requirements-dev.txt`.
- [x] CI pipeline: ruff → mypy → pytest → gitleaks → trivy in `.github/workflows/ci.yml`. **Red build blocks merge still needs a human step:** enable "require status checks to pass" in GitHub → Settings → Branches for `dev`/`main`. Can't be done from repo files.

**Exit:** clean history (outstanding — see above), zero secrets in the repo (true even before rotation, per the audit above), CI green with tests that actually execute (true), image builds non-root and healthchecks (true, pending a real `docker build`).

---

## Phase 1 — Foundations
**~3 weeks · the reshaping phase**

Tenancy touches every layer, so it goes first. Doing it after features means doing every feature twice.

- [ ] Postgres + SQLAlchemy 2.0 async + Alembic. Schema from ARCHITECTURE.md §5.
- [ ] Tenants, users, roles. JWT access + rotating refresh. argon2id.
- [ ] **Row-level security** on every tenant table; session sets `SET LOCAL app.tenant_id`.
- [ ] Migrate the vector store to pgvector: HNSW + GIN indexes, RRF hybrid ranking. **Delete the pickle store entirely.**
- [ ] Move `_document_registry` and conversations into Postgres.
- [ ] Port agents into `app/` with injected providers; delete the legacy tree.
- [ ] Route the API through `services/`; remove the `_extract_citations` layering violation.
- [ ] RFC 7807 error responses; request-ID middleware; structured JSON logging.
- [ ] Tenant isolation tests — explicit negative tests per repository.

**Exit:** two tenants cannot see each other's data (proven by test); API restart loses nothing; no pickle, no module-level mutable state, no legacy tree.

---

## Phase 2 — Durable ingestion
**~2 weeks**

- [ ] Redis + arq worker pool. Ingestion moves off `BackgroundTasks`.
- [ ] Retries with backoff, dead-letter queue, per-document status and error surfaced to the UI.
- [ ] S3/MinIO storage with tenant-prefixed keys; presigned upload URLs.
- [ ] Content-hash dedupe — re-uploading a document links to existing chunks instead of re-embedding.
- [ ] Structure-aware chunking (800/120), respecting headings and tables.
- [ ] Bounded-concurrency embedding. *(provider done)*
- [ ] Magic-byte file validation, per-tenant quotas, SSRF guard on URL ingestion.
- [ ] Formats beyond PDF: DOCX, TXT, MD, HTML.

**Exit:** a mid-ingestion deploy loses no documents; a 200-page PDF ingests in under two minutes; failed jobs are visible, retryable, and never stuck in `processing`.

---

## Phase 3 — Answer quality
**~3 weeks · where the product gets good**

Do this *after* the golden set exists. Optimising retrieval without measurement is guessing with extra steps.

- [ ] **Golden evaluation set** — 100+ question/answer/expected-source triples across the corpus. Build this first.
- [ ] Eval runner in CI: recall@k, MRR, groundedness, citation precision. Report per PR.
- [ ] **Reranker node** (`bge-reranker-base`): 40 candidates → 5. Expect the largest single quality jump.
- [ ] **Verifier node**: claim-level groundedness, retry-on-low-score, confidence surfaced to the UI.
- [ ] Collapse the planner's four sequential LLM calls into one structured call.
- [ ] Planner routing: `needs_retrieval=False` short-circuits greetings and meta-questions.
- [ ] Parallel sub-query retrieval via `asyncio.gather`.
- [ ] Fix chunk dedup — hash full content, not `text[:120]`.
- [ ] Prompt-injection hardening: delimited untrusted context, never interpolated into instructions.

**Exit:** golden-set recall@5 and groundedness both improved by a documented margin over the Phase 1 baseline; p95 query latency down despite the added nodes; every prompt change in this phase has before/after numbers.

---

## Phase 4 — Product surface
**~3 weeks**

- [ ] Conversations persisted server-side; TanStack Query replaces `localStorage` as source of truth.
- [ ] Split `Chat.tsx`; add error boundaries, SSE reconnect, abort-on-unmount.
- [ ] Citation UX: hover preview, click-to-source with page anchor, low-confidence styling.
- [ ] Collections — group documents, scope queries to a collection.
- [ ] Team workspaces: invites, roles, shared collections.
- [ ] Accessibility pass; Playwright E2E on the upload → query → cite path.
- [ ] Onboarding: sample corpus so an empty account is not a dead end.

**Exit:** a new user reaches a cited answer within three minutes without documentation; conversations sync across devices; keyboard-only flow works end to end.

---

## Phase 5 — Operate
**~2 weeks**

- [ ] OpenTelemetry traces spanning every graph node with chunk IDs and scores.
- [ ] Dashboards: latency percentiles, tokens and cost per tenant, groundedness distribution, queue depth, cache hit rate.
- [ ] Alerts: `TenantIsolationError` (page immediately), provider errors, queue backlog, groundedness regression.
- [ ] Rate limiting and quota enforcement per tenant.
- [ ] Audit log for every document read/write/delete.
- [ ] GDPR: export and delete-my-data, both exercised by a test.
- [ ] Runbooks: provider down, queue backed up, bad deploy rollback.
- [ ] Load test to a defined concurrency target; document where it breaks.

**Exit:** a bad answer can be root-caused from traces in under five minutes; on-call has a runbook for every alert that can fire.

---

## Deliberately deferred

Named so they stop being reopened in every planning conversation.

| Deferred | Until |
|---|---|
| Fine-tuning a domain model | Real usage data exists. Retrieval quality dominates model quality at this stage. |
| GraphRAG / knowledge graphs | Reranking and verification are measured. Much cheaper wins first. |
| Multi-modal (images, tables as images) | Text pipeline is solid. |
| Agentic web search | Document grounding is the differentiator; adding the open web dilutes the trust story. |
| Self-hosted model serving (vLLM) | Ollama is the bottleneck *and* it has been measured to be. |
| Mobile apps | Web product has retention. |

---

## Guiding principles

**Security before features.** Phase 0 and the tenancy work in Phase 1 are not negotiable, and they cannot be retrofitted cheaply.

**Measure before optimising.** Phase 3 builds the golden set before touching retrieval, on purpose. An unmeasured retrieval change is a coin flip that costs a week.

**Delete as you migrate.** Porting a module without deleting the original leaves two sources of truth. That is how a three-week migration becomes a permanent condition.

**One phase at a time.** Every phase assumes the previous phase's invariants. Starting Phase 3 with no tenancy means rewriting Phase 3.
