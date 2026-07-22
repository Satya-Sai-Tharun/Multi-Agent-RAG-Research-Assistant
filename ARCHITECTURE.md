# Architecture

Target design for taking this system from experiment to a multi-tenant SaaS product.

- **Status:** target state. Parts marked *(current)* describe what exists today.
- **Audience:** engineers and AI agents working in this repo.
- **Companion docs:** [`AGENTS.md`](./AGENTS.md) for working rules, [`ROADMAP.md`](./ROADMAP.md) for sequencing.

---

## 1. Where the experiment stands

The prototype works and the agent decomposition is sound. The problems are all in the layers *around* the agents.

### What to keep

| Thing | Why it survives |
|---|---|
| Agent decomposition (plan → retrieve → synthesize) | Correct separation. The target design extends it rather than replacing it. |
| LangGraph orchestration | Right primitive for stateful, branching, resumable pipelines. |
| Hybrid dense + sparse retrieval | The instinct is correct; only the implementation needs replacing. |
| HyDE query expansion | Genuinely improves recall on sparse corpora. |
| SSE token streaming end-to-end | Already works, already the right transport. |
| Citation extraction from chunk metadata | The grounding story is the product's differentiator. |

### What blocks productionisation

Ordered by severity.

**1. No tenancy, no authentication, no authorization.**
Every endpoint is anonymous. `_document_registry` is a module-level dict shared by every caller. Any user can read, query and delete any other user's documents. This is not a missing feature — it is the single change that reshapes every other layer, which is why it is Phase 0.

**2. Secrets and user data were committed.**
`backend/.env` (containing a private LAN address), three résumé PDFs, and the vector index pickle were tracked in git. Now untracked and ignored — **but they remain in history and must be purged separately** (see §10).

**3. The vector store cannot survive production.**
`NumpyVectorStore` holds every embedding in one process's RAM, `pickle.dump`s the entire corpus on every single upsert, and refits TF-IDF over all documents on every write. Cost per write is O(corpus), not O(chunk). It cannot be shared across replicas, has no transactional guarantee, and `pickle.load` on an attacker-influenced file is arbitrary code execution.

**4. State lives in process memory.**
`_document_registry` and the chat history are in RAM and browser `localStorage` respectively. Restart the API and every document's metadata is gone while its chunks remain orphaned in the index. Run two replicas and they disagree about reality.

**5. Ingestion runs in `BackgroundTasks`.**
FastAPI background tasks die with the worker. A 200-page PDF that takes four minutes to embed is lost on any deploy, crash or scale-in event, and the document is stranded in `processing` forever with no retry and no dead-letter path.

**6. The test suite is broken — 6 of 8 tests fail.**
Verified by running it. `tests/test_agents.py` imports `TextSplitter` from `agents.ingestion`, which no longer exists (replaced by `RecursiveCharacterTextSplitter`), and the synthesizer tests fail on a stale import path. The two that pass are Pydantic schema checks. Effective coverage of the agent pipeline is zero, and the suite has evidently not been run in some time.

**7. Configuration is inconsistent and unvalidated.**
`config.py` defaults to `llama3.2:3b`; `.env` overrides with `gemma4:latest`; the README documents a third thing. Nothing validates that the configured model is actually pulled, so failures surface as confusing 500s at query time rather than at boot.

**8. Layering violations.**
`routes.py` reaches into `synthesizer_agent._extract_citations` — a private method on an agent — to build SSE metadata. The HTTP layer knows the agent layer's internals, so neither can change independently.

**9. Errors leak internals.**
The global handler returns `str(exc)` to the client, which will happily include connection strings, filesystem paths and stack context.

**10. No observability.**
No request IDs, no tracing, no token accounting, no retrieval-quality metrics. When a user reports a bad answer there is no way to reconstruct which chunks were retrieved or which prompt produced it.

**11. Correctness gaps in retrieval.**
Chunk deduplication keys on `text[:120]`, so two genuinely different chunks sharing a boilerplate header collapse into one and real content is silently dropped. Hybrid scoring adds a normalised cosine score to an unnormalised TF-IDF score with fixed 0.7/0.3 weights — the two are on different scales, so the blend is not meaningful.

**12. Docker and dependency issues.** *(fixed — ROADMAP.md Phase 0)*
~~The backend image builds on `python:3.14-slim`, ahead of stable support for much of the pinned stack. It runs as root, has no healthcheck, no multi-stage build, and no non-root user. Both `ollama` and `httpx` are dependencies though only `httpx` is used.~~
Now: `python:3.12-slim`, multi-stage (wheels built in a `builder` stage, runtime stage has no compiler), runs as uid 1000, `HEALTHCHECK` against `/api/health`, `.dockerignore` keeps `.env`/`tests/`/local data out of the build context. The unused `ollama` dependency was removed from `requirements.txt`.

---

## 2. Target system

```
                          ┌────────────────────────────┐
   Browser  ──────────────│   Next.js (App Router)     │
                          │   RSC · SSE · Zustand      │
                          └─────────────┬──────────────┘
                                        │ HTTPS
                          ┌─────────────▼──────────────┐
                          │  Edge: TLS · WAF · rate     │
                          │  limit · auth introspection │
                          └─────────────┬──────────────┘
                                        │
      ┌─────────────────────────────────▼────────────────────────────────┐
      │                     FastAPI application                          │
      │                                                                  │
      │  api/v1  ──►  services  ──►  agents (LangGraph)  ──► providers   │
      │     │            │               │                      │        │
      │  HTTP only   orchestration    reasoning            I/O adapters  │
      │  no logic    tx boundaries    no I/O               swappable     │
      │                  │                                               │
      │             repositories ──────────────────────────┐             │
      └────────────────────┬───────────────────────────────┼─────────────┘
                           │                               │
         ┌─────────────────▼──────┐   ┌──────────┐   ┌─────▼──────────┐
         │  Postgres + pgvector   │   │  Redis   │   │  S3 / MinIO    │
         │  tenants · documents   │   │  cache   │   │  raw uploads   │
         │  chunks · conversations│   │  queue   │   │                │
         │  ROW LEVEL SECURITY    │   │  limits  │   │                │
         └────────────────────────┘   └────┬─────┘   └────────────────┘
                                           │
                                  ┌────────▼─────────┐
                                  │  Worker pool     │
                                  │  ingestion jobs  │
                                  │  retries · DLQ   │
                                  └──────────────────┘
```

### Layer contract

Dependencies point strictly downward. A layer may call the layer below it and never the layer above.

| Layer | Owns | Must not |
|---|---|---|
| `api/` | HTTP, serialization, status codes, SSE framing | Contain business logic or touch repositories |
| `services/` | Use-case orchestration, transaction boundaries, authorization | Know about HTTP or SQL dialects |
| `agents/` | Reasoning, prompting, graph control flow | Perform I/O directly — providers are injected |
| `providers/` | Adapters to LLMs, embeddings, storage | Contain domain rules |
| `repositories/` | Persistence, tenant-scoped queries | Contain reasoning |
| `domain/` | Pure types and rules | Import from any layer above |

The one rule worth stating explicitly: **agents receive their providers, they never import a concrete one.** That is what makes the agent pipeline testable in milliseconds without Ollama running, and what makes swapping providers a config change.

---

## 3. Backend layout

```
backend/app/
├── main.py                    # composition root: wire deps, mount routers
├── api/
│   ├── deps.py                # FastAPI dependencies: auth, tenant, services
│   ├── errors.py              # AppError → RFC 7807 problem+json
│   ├── middleware.py          # request ID, timing, tenant binding
│   └── v1/
│       ├── router.py
│       └── routes/            # auth · documents · collections · query · health
├── core/
│   ├── config.py              # ✅ typed settings, production invariants
│   ├── errors.py              # ✅ typed error hierarchy
│   ├── logging.py             # ✅ structured logging + context vars
│   ├── tenancy.py             # ✅ TenantContext
│   ├── security.py            # JWT, argon2, API keys
│   └── telemetry.py           # OpenTelemetry traces + metrics
├── domain/
│   ├── models.py              # ✅ Document, Chunk, ScoredChunk, Citation, Answer
│   └── chunking.py            # structure-aware splitting
├── agents/
│   ├── base.py                # Agent ABC with injected providers
│   ├── state.py               # ✅ GraphState + NodeTrace
│   ├── graph.py               # LangGraph assembly
│   ├── planner.py    retriever.py    reranker.py
│   ├── synthesizer.py         verifier.py
├── providers/
│   ├── llm/                   # ✅ base · ollama · lmstudio · openai · registry (+caching)
│   ├── embeddings/            # ✅ base · ollama · registry
│   └── storage/               # ✅ base · local · registry
├── repositories/
│   ├── vector.py              # ✅ VectorStore protocol + PgVectorStore target
│   └── documents.py  conversations.py  tenants.py
├── services/
│   ├── ingestion_service.py   query_service.py   document_service.py
├── workers/
│   ├── queue.py               # arq/Celery app
│   └── tasks.py               # ingest_document, reindex_tenant
└── db/
    ├── session.py  models.py  migrations/   # SQLAlchemy 2.0 async + Alembic
```

✅ = scaffolded in this repo now.

---

## 4. The agent pipeline

Two nodes are added to the current three. Both address measured failure modes rather than theoretical ones.

```
              ┌──────────┐
   query ────►│ Planner  │  decompose · classify · HyDE · route
              └────┬─────┘
                   │
        needs_retrieval?
         ┌─────────┴──────────┐
        no                   yes
         │                    ▼
         │              ┌──────────┐
         │              │Retriever │  hybrid search per sub-query (parallel)
         │              └────┬─────┘
         │                   ▼
         │              ┌──────────┐
         │              │ Reranker │  cross-encoder, 40 candidates → 5
         │              └────┬─────┘   ◄── NEW
         │                   │
         └──────────┬────────┘
                    ▼
              ┌──────────┐
              │Synthesize│  stream tokens with inline citations
              └────┬─────┘
                   ▼
              ┌──────────┐
              │ Verifier │  claim-level groundedness check
              └────┬─────┘   ◄── NEW
                   │
         grounded? ─── no, retries left ──► back to Retriever (broadened)
                   │
                  yes ──► answer
```

**Reranker.** Bi-encoder retrieval optimises for recall and is mediocre at precision. Pulling 40 candidates and reranking to 5 with a cross-encoder (`bge-reranker-base`, ~120ms on CPU) is consistently the single highest-leverage retrieval improvement available, and it lets the synthesis context shrink — which is both cheaper and more accurate, since long contexts degrade attention to the middle.

**Verifier.** The current prompt instructs the model not to hallucinate, and hopes. The verifier splits the drafted answer into claims and checks each against the retrieved chunks, returning a groundedness score. Below threshold, the graph retries with broadened retrieval; still below, the answer ships flagged with low confidence rather than presented as fact. This turns "trust the prompt" into a measurable, alertable number.

**Planner routing.** `needs_retrieval=False` short-circuits greetings and meta-questions ("what documents do I have?"), which currently burn a full plan → embed → search → synthesize cycle to answer "hello".

### Retrieval fixes

| Current | Target | Why |
|---|---|---|
| Dedup on `text[:120]` | Dedup on content hash + chunk ID | Prevents silently dropping distinct chunks that share a header |
| `0.7·cosine + 0.3·tfidf` | Reciprocal rank fusion | Scale-free; no retuning when the embedding model changes |
| Sequential sub-query retrieval | `asyncio.gather` | 3 sub-queries in the time of 1 |
| Fixed 500-char chunks | Structure-aware, 800 with 120 overlap | Respects headings and tables instead of severing them |
| Sequential embedding | Bounded concurrency (4) | Minutes → seconds on large PDFs |

---

## 5. Data model

```sql
tenants        (id, name, plan, created_at)
users          (id, tenant_id, email, password_hash, role)
collections    (id, tenant_id, name)                  -- document grouping
documents      (id, tenant_id, collection_id, name, source_type, storage_key,
                content_hash, status, chunk_count, page_count, error, ...)
chunks         (id, tenant_id, document_id, ordinal, page, text, token_count,
                metadata jsonb, embedding vector(768), tsv tsvector GENERATED)
conversations  (id, tenant_id, user_id, title, created_at)
messages       (id, conversation_id, role, content, citations jsonb,
                groundedness, token_usage jsonb)
ingestion_jobs (id, tenant_id, document_id, status, attempts, last_error)
audit_log      (id, tenant_id, actor_id, action, resource, ip, at)
```

**Two-layer tenant isolation, deliberately redundant:**

1. Every repository method takes `tenant_id` as a *required keyword argument* — it is syntactically impossible to query without stating whose data you are reading.
2. Postgres row-level security on the same `tenant_id`, set per-transaction from the verified token via `SET LOCAL app.tenant_id`.

Layer 1 catches mistakes in code review. Layer 2 means a bug that slips through still cannot leak data. For a product whose entire value proposition is "your private documents," one layer is not enough.

`content_hash` deduplicates re-uploads within a tenant — upload the same PDF twice and the second one links to the existing chunks instead of re-embedding.

---

## 6. Security

| Control | Approach |
|---|---|
| AuthN | JWT access (30 min) + rotating refresh (14 d); argon2id passwords; API keys for programmatic use |
| AuthZ | Role per tenant (owner/admin/member/viewer), enforced in `services/`, never in routes |
| Tenant isolation | Required `tenant_id` kwarg + Postgres RLS (§5) |
| Upload safety | Magic-byte sniffing (not extension), size cap pre-read, per-tenant quota, optional AV scan |
| SSRF | URL ingestion blocks private/link-local/metadata ranges, follows a redirect allowlist, caps response size |
| Prompt injection | Document content is delimited and labelled untrusted; system instructions are never interpolated with retrieved text; the verifier is a second check on instruction-following |
| Deserialization | **No `pickle` anywhere.** The current store `pickle.load`s a file from disk, which is RCE if that file is ever attacker-influenced |
| Secrets | Env only, never committed; `.env.example` documents shape; validated at boot |
| Error responses | RFC 7807, no internal detail — `str(exc)` never reaches a client |
| Rate limiting | Redis token bucket per tenant and per IP |
| Audit | Every document read/write/delete logged with actor and IP |
| Data deletion | Tenant-prefixed storage keys make GDPR erasure a single prefix delete + `ON DELETE CASCADE` |

---

## 7. Observability

Three questions must be answerable within minutes of a user complaint: *what did we retrieve, what prompt did we send, why was it slow.*

- **Traces** — OpenTelemetry spans per graph node, with chunk IDs and scores as attributes. One trace shows the full plan → retrieve → rerank → synthesize → verify path.
- **Logs** — JSON, with `request_id` / `tenant_id` / `user_id` bound in middleware and carried through context vars.
- **Metrics** — retrieval latency (p50/p95/p99), tokens per request per tenant, groundedness distribution, cache hit rate, ingestion queue depth and failure rate, cost per query.
- **Evaluation** — a golden set of question/answer/expected-source triples, run in CI. Track recall@k, MRR, groundedness, and citation precision. **A retrieval change that is not measured against the golden set is not an improvement, it is a guess.**

---

## 8. Frontend

The React tree is reasonable; the data layer is not. Chat history lives only in `localStorage`, so it is per-browser, unsynced, unshareable, and lost when the user clears site data.

- Server state → TanStack Query (documents, conversations, health) against the API.
- Client state → Zustand for UI only (sidebar, composer draft, filters).
- Conversations persist server-side; `localStorage` becomes an offline cache, not the source of truth.
- Split `Chat.tsx` (470 lines) into `MessageList` / `MessageBubble` / `CitationPopover` / `Composer` / `AgentTrace`.
- Add an error boundary, a real SSE reconnect path with backoff, and abort-on-unmount for in-flight streams.
- Accessibility: live regions for streaming tokens, keyboard-navigable citations, visible focus states.
- Tests: Vitest + Testing Library for components, Playwright for upload → query → cite.

---

## 9. Delivery

- **Images** — multi-stage builds, non-root user, pinned digests, `HEALTHCHECK`, distroless or slim runtime. Pin Python to 3.12 (3.14 is ahead of stable support for much of this stack).
- **CI** — lint (ruff) → typecheck (mypy strict on `domain/`, `services/`, `providers/`) → unit → integration (testcontainers Postgres) → build → scan (trivy, gitleaks) → eval suite.
- **Migrations** — Alembic, forward-only, applied as a job before rollout.
- **Deploy** — blue/green or rolling with readiness gates. Readiness must check Postgres, Redis *and* provider reachability, or traffic arrives before the model does.
- **Environments** — dev (compose) → staging (prod parity, seeded) → prod.

---

## 10. Immediate actions

Ordered. The first two are not optional.

1. **Purge git history.** *(still outstanding — needs explicit sign-off, see ROADMAP.md Phase 0)* The files are untracked now, but `.env` and three résumé PDFs remain in every clone. Run `git filter-repo --path backend/.env --path backend/uploads --path backend/chroma_db --invert-paths`, force-push, and notify anyone with a clone. Audited every historical `.env` — no API keys or credentials were ever in it, so there's nothing to rotate; the résumé PDFs (PII) are the real reason this still needs doing.
2. **Fix the test suite.** *(done)* `pytest tests/test_agents.py` — 8 of 8 passing.
3. Introduce tenancy and auth — reshapes everything else, so it goes first among features.
4. Migrate the vector store to Postgres + pgvector; delete the pickle path entirely.
5. Move ingestion to a durable queue with retries and a dead-letter path.
6. Add the reranker; measure against a golden set before and after.
7. Add the verifier and start recording groundedness.
8. Instrument: request IDs, traces, token accounting.

See [`ROADMAP.md`](./ROADMAP.md) for phasing and exit criteria.
