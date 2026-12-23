# Architecture

Target design for the Rust rewrite, and an honest account of what the prototype does today.

- **Status:** in progress. The Rust code so far is the evaluation client, tenancy (section 4), accounts with sessions, and ingestion (section 7). Section 1 describes the running prototype; the rest is the target.
- **Companion docs:** [`AI_IMPLEMENTATION_PLAN.md`](./AI_IMPLEMENTATION_PLAN.md) (how we migrate), [`ROADMAP.md`](./ROADMAP.md) (order and exit criteria), [`AGENTS.md`](./AGENTS.md) (working rules).

The product promise is **grounded answers over private documents**. Two consequences decide most arguments below:

1. An ungrounded answer is worse than no answer.
2. Cross-tenant leakage is existential.

It ships as **open-source software that people host themselves**. One installation serves one person or organisation; a tenant is a workspace inside it. There is no billing, hosted service or managed GPU capacity to design for.

---

## 1. Limitations today

What runs is the Python prototype in `backend/{agents,api,core,db}` and the Next.js app in `frontend/`. The `backend/app/` tree is a scaffold: providers and config exist, but no route, service or agent uses them, and every `PgVectorStore` method raises `NotImplementedError`.

Evidence labels: **reproduced** means it was triggered by running the code on 2026-12-22; **read** means it follows directly from the source.

### Correctness bugs

| # | Problem | Where | Evidence |
|---|---|---|---|
| 1 | **Fixed 2026-12-22: search could crash after any delete.** `delete_document` never rebuilt the TF-IDF matrix, so dense and sparse scores had different lengths until the next upload or restart. The retriever swallowed the exception and the user was told nothing relevant was found. | `db/vector_store.py`, `agents/retriever.py` | reproduced |
| 2 | **Invented text enters the answer prompt.** The planner appends a hypothetical (HyDE) paragraph to each sub-query. Multi-hop synthesis then prints that sub-query, fabrication included, next to the real evidence. | `agents/planner.py`, `agents/synthesizer.py` | reproduced |
| 3 | **Outages look like missing knowledge.** Retrieval errors return `[]`, which becomes "I couldn't find any relevant information". | `agents/retriever.py` | read |
| 4 | **Failed ingestion reports success.** Unreadable PDFs and failed URL fetches return zero chunks, and the route marks the document `ready`. | `agents/ingestion.py`, `api/routes.py` | extraction reproduced; status read |
| 5 | **Retries never run in the new providers.** `@retry` watches for `httpx` errors, but the method converts them to `ProviderError` first. One attempt is made, not three. | `app/providers/` | reproduced for LM Studio chat and Ollama embeddings; read for Ollama chat |
| 6 | **"Citations" are everything retrieved,** not what the answer cites. Inline `[Source: …]` markers are never checked. | `agents/synthesizer.py` | read |
| 7 | **Follow-ups lose the last answer.** History is `slice(-7, -1)` over a list that does not yet contain the new message, so the most recent assistant turn is dropped. | `components/Chat.tsx` | read |
| 8 | **The prompt can overflow the context window.** Three sub-queries with 11 chunks of 500 characters is roughly 4,000 tokens before instructions and history, against a 4,096-token window shared with the output. Nothing counts tokens. | `agents/synthesizer.py`, `core/config.py` | read (estimate) |
| 9 | **Multi-hop bypasses dedup and the chunk cap,** because it reads the raw per-sub-query results. | `agents/synthesizer.py` | read |
| 10 | **Dedup drops real content.** It keys on the first 120 characters, so chunks sharing a header collapse. | `agents/retriever.py` | read |
| 11 | **`POST /process/{id}` does nothing** and returns `indexing_complete`. | `api/routes.py` | read |

### Security and privacy

- No authentication, tenancy or authorization. Every caller can read, query and delete everything.
- `pickle.load` on the index file: arbitrary code execution if the file is ever attacker-influenced.
- URL ingestion fetches any address, including private networks and cloud metadata endpoints (SSRF).
- The global error handler returns `str(exc)` to clients.
- Deleting a document leaves the uploaded file on disk.
- Retrieved text is placed in prompts with no untrusted-data boundary.
- Three résumé PDFs, an old `.env` and an index pickle were purged from `dev` and `main` on 2026-12-22, but GitHub still serves the old commits through pull requests 1 to 3. An earlier audit recorded in the roadmap found no credentials in the `.env` versions; the résumés are personal data.
- PyMuPDF is licensed AGPL-3.0 or commercial. Our source is Apache-2.0, but anyone distributing it together with PyMuPDF must meet AGPL terms.

### Operability

- The document registry is a module-level dict. A restart loses every document's metadata while its chunks stay in the index.
- Ingestion uses `BackgroundTasks`: a restart strands documents in `processing`, with no retry.
- PDF parsing and `requests.get` block the event loop, stalling every other request.
- Each upload rewrites the entire index and refits TF-IDF over the whole corpus.
- Planning costs 2 LLM calls plus 2 per sub-query, all sequential: 8 for a three-part question. Sub-queries are also searched sequentially, and chunks are embedded one at a time.
- No request IDs, traces, token counts or retrieval metrics.

### Retrieval quality

- Unmeasured until 2026-12-23. The first baseline is in [`evals/`](./evals/README.md).
- `0.7 × cosine + 0.3 × TF-IDF` uses fixed weights that were never tuned against data.
- `nomic-embed-text` expects `search_query:` and `search_document:` prefixes. Neither tree sends them.
- `CHUNK_SIZE` is documented as tokens but measures characters.

### Frontend

- Chat history lives only in `localStorage`.
- Streams cannot be cancelled, have no timeout, and leave the UI loading if the connection closes without a `done` event.
- Answers render as plain text; citations do not open the source; there are no ARIA attributes.
- `axios`, `eventsource-parser` and both Radix packages are installed but unused.

### Keep

The plan → retrieve → synthesize split, hybrid retrieval, HyDE (for dense search only), and SSE streaming are sound ideas. The rewrite keeps all four.

---

## 2. Target system

```
 Browser
 ┌─────────────────────────┐
 │ Leptos app (WASM, CSR)  │
 └───────────┬─────────────┘
             │ same origin: static files, JSON, SSE, session cookie
 ┌───────────▼───────────────────────────────────────────┐
 │ rag serve            axum                             │
 │   api → services → pipeline → providers               │
 │              └───→ repos                              │
 └──────┬───────────────────────┬────────────────┬───────┘
        │                       │                │
 ┌──────▼─────────────┐  ┌──────▼───────┐  ┌─────▼──────────────┐
 │ Postgres + pgvector│  │ Object store │  │ Model server       │
 │ data · vectors     │  │ disk or S3   │  │ OpenAI-compatible: │
 │ full text · jobs   │  │              │  │ Ollama, LM Studio, │
 │ traces · RLS       │  │              │  │ OpenAI             │
 └──────▲─────────────┘  └──────▲───────┘  └─────▲──────────────┘
        │                       │                │
 ┌──────┴───────────────────────┴────────────────┴───────┐
 │ rag worker           same binary, separate process    │
 │   claim job → extract (child process) → chunk → embed │
 └───────────────────────────────────────────────────────┘
```

One Rust binary, `rag`, with subcommands `serve`, `worker`, `migrate`, `eval` and the internal `extract`. One stateful service, Postgres, plus object storage.

### Decisions

| Decision | Choice | Why | Reconsider when |
|---|---|---|---|
| Backend | Rust, axum, tokio, sqlx | Requested. The practical gains are compile-time enforcement of tenancy and pipeline states, CPU work that does not stall a shared event loop, and a single deployable. **Not faster answers:** model time dominates. | — |
| Frontend | Leptos, client-side rendered, served by `rag serve` | Requested. The app sits behind a login, so server rendering has no SEO value. Same origin removes CORS and allows `HttpOnly` cookies. DTOs are shared with the server. | The Leptos gate fails (see plan, stage 4). Then keep Next.js on the same API. |
| Orchestration | Plain async functions | The pipeline is a line with one bounded retry. A graph framework adds state plumbing and nothing else. | Runs must pause and resume across processes |
| Queue | Postgres table, `FOR UPDATE SKIP LOCKED` | Enqueue commits in the same transaction as the document row. No Redis to run. | Queue load measurably affects queries |
| Vectors | pgvector, **exact scan per tenant first** | Exact search has perfect recall and no filtering surprises. | Measured p95 exceeds budget; then HNSW (section 5) |
| Model access | One OpenAI-compatible client | Ollama, LM Studio and OpenAI all speak it. Replaces three hand-written clients. | A required provider does not |
| Browser auth | Opaque session cookie, hash stored in Postgres | Revocable immediately, no refresh rotation, no token in JavaScript | Third-party clients need delegated access |
| Observability | `tracing` JSON logs plus a `query_traces` table | One SQL query explains a bad answer | Multiple services need correlating; then OpenTelemetry |

**Dropped from the previous design:** Redis, arq/Celery, LangGraph, LangChain, JWT with refresh rotation, a class per model vendor, and Node.js at runtime.

---

## 3. Workspace

```
Cargo.toml              workspace, shared versions and lints
crates/
├── api-types/          request/response DTOs and the SSE event enum; builds for wasm32
├── server/             the `rag` binary
│   └── src/
│       ├── main.rs     subcommands, wiring
│       ├── config.rs   typed settings; the only place env vars are read
│       ├── error.rs    AppError → problem+json
│       ├── api/        axum routes, extractors, SSE framing
│       ├── services/   use cases, authorization, transaction boundaries
│       ├── pipeline/   plan, retrieve, rerank, synthesize, verify, prompts
│       ├── ingest/     extract, chunk, job loop
│       ├── providers/  chat, embeddings, storage, URL fetcher
│       └── db/         TenantTx, SystemDb, repository functions
└── web/                Leptos app
migrations/             SQL, run by `rag migrate`
evals/                  golden set (synthetic or public documents only) and results
```

Three crates because there are three compile targets. Layers inside `server` are modules; split one into a crate only when build times or a second consumer demand it.

| Layer | Owns | Must not |
|---|---|---|
| `api` | HTTP, validation, status codes, SSE framing | Contain business rules or SQL |
| `services` | Use cases, authorization, transactions | Know about HTTP |
| `pipeline` | Reasoning, prompts, control flow | Perform SQL or build HTTP requests itself |
| `providers` | External I/O | Contain domain rules |
| `db` | SQL | Contain reasoning |

There are no traits with a single implementation. Tests point the real model client at a local stub server, which also exercises timeouts, retries and stream parsing. Add a trait when a second implementation exists.

---

## 4. Tenancy

The previous design required `tenant_id` as a keyword argument. Rust allows something stronger: **code that forgets the tenant does not compile.**

```rust
pub struct TenantTx<'c> { tx: Transaction<'c, Postgres> }

impl Db {
    // The only way to obtain a TenantTx.
    pub async fn tenant(&self, ctx: &TenantContext) -> Result<TenantTx<'_>, AppError> {
        let mut tx = self.pool.begin().await?;
        // `true` = local to this transaction, so pooled connections cannot carry it over.
        sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
            .bind(ctx.tenant_id().to_string())
            .execute(&mut *tx)
            .await?;
        Ok(TenantTx { tx })
    }
}
```

- Tenant data functions exist only as methods on `TenantTx`. The raw pool is private to `db`.
- `TenantContext` has private fields. Only the authentication extractor and the worker's job loader can build one, never from a body, query parameter or header value.
- Tables read before a tenant is known (`users`, `sessions`, `memberships`, `jobs`) go through a separate, small `SystemDb`. It uses its own database role with no grants on tenant tables.

Row-level security is the second, independent layer:

```sql
ALTER TABLE chunks ENABLE ROW LEVEL SECURITY;
ALTER TABLE chunks FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON chunks
  USING      (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
  WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
```

Details the earlier schema missed:

- Table owners bypass RLS unless it is `FORCE`d. Superusers and `BYPASSRLS` roles always bypass it. The application role must be neither, and `rag serve` checks this at boot.
- An unset tenant must yield zero rows. After a transaction-local setting ends it can read back as an empty string, hence `NULLIF`.
- Foreign keys between tenant tables include `tenant_id`, so a chunk cannot reference another tenant's document.

**Never hold a `TenantTx` across a model call.** Generation takes seconds to minutes and would exhaust the pool. Read, commit, generate, then open a new transaction to save.

---

## 5. Data model

```sql
-- system tables (SystemDb)
tenants     (id, name, created_at)
users       (id, email UNIQUE, password_hash, created_at)
memberships (tenant_id, user_id, role)                 -- owner | admin | member | viewer
sessions    (token_hash PRIMARY KEY, user_id, tenant_id, expires_at)
jobs        (document_id PRIMARY KEY, tenant_id, attempts, run_after, locked_until, lock_token)

-- tenant tables (TenantTx + RLS)
documents     (id, tenant_id, name, source_kind, source_url, content_hash,
               status, page_count, error_code, created_at,
               UNIQUE (tenant_id, id), UNIQUE (tenant_id, content_hash))
chunks        (id, tenant_id, document_id, ordinal, page, heading, text, token_count,
               embedding vector(768), embedding_model, tsv tsvector GENERATED)
conversations (id, tenant_id, user_id, title, created_at)
messages      (id, tenant_id, conversation_id, role, content, status, verdict, created_at)
citations     (tenant_id, message_id, marker, chunk_id, document_name, page, quote)
query_traces  (id, tenant_id, message_id, node, duration_ms, tokens_in, tokens_out, detail jsonb)
```

- `jobs` holds IDs only, because the worker reads it across tenants. The application role may add a job for its own tenant, in the same transaction as the document, and cannot read the queue. A finished or failed job is deleted; `documents` holds the outcome.
- A stored file is named by tenant and document ID, so no path is stored.
- `citations.quote` stores a snapshot, so an old answer stays checkable after a re-index. Deleting a document deletes its chunks, stored file and quotes.
- `embedding_model` is stored per chunk. Changing models means a full re-index: old and new vectors are not comparable, yet similarity scores would still look plausible.

### Search

- **Dense:** cosine distance over the tenant's chunks, using the sub-query plus its HyDE text.
- **Sparse:** Postgres full text, using **only the sub-query**, never HyDE. Terms are combined with OR; the default AND parsing returns nothing for long questions.
- **Fusion:** reciprocal rank fusion, `Σ 1 / (60 + rank)`. It uses ranks, so score scales do not matter.

Start with a B-tree index on `(tenant_id, document_id)` and an exact vector scan. When a real tenant exceeds the latency budget, add HNSW **with** `hnsw.iterative_scan`: a plain HNSW search filters after the index scan, so a small tenant in a large table can get fewer results than requested, or none. Compare recall with exact search before switching.

---

## 6. Query pipeline

```
question + history
      │
   Plan ───────── one structured call: standalone question, sub-queries, HyDE, needs_retrieval
      │
   Retrieve ───── sub-queries in parallel → RRF → dedupe by chunk ID
      │
   Rerank ─────── cross-encoder, scored against the standalone question
      │
   Enough evidence? ── no ──► broaden once ── still no ──► "not in your documents"
      │ yes
   Synthesize ─── stream tokens with [n] markers
      │
   Resolve ────── map [n] to chunks, drop markers that match nothing
      │
   Verify ─────── support score, sent as a label
      │
   Persist message, citations, traces
```

**The retry happens before generation, not after.** The previous design looped from the verifier back to retrieval, but by then the user has already read the streamed answer. Checking the evidence first keeps streaming honest; the verifier only labels and never silently rewrites.

Rules:

- **HyDE is a search key, not evidence.** The type passed to synthesis has no field for it.
- **Errors are not empty results.** `Ok(vec![])` means nothing matched; `Err` means search failed. The user sees different messages.
- **Count tokens.** Budget = context window − output reserve − instructions − history. Add chunks in rank order until it is full, and record what was dropped. Ollama's OpenAI-compatible endpoint takes its context size from server or model configuration, not from the request, so that value must match ours.
- **Degrade on planner failure.** Malformed output means "search the raw question", not a 500.
- **Retrieved text is untrusted.** It goes in a delimited data block, never in instructions. Delimiters reduce prompt injection but do not prevent it, so the pipeline has no tools and no side effects to hijack.
- **The verifier and reranker must earn their place.** Both add latency, and small local models may judge support poorly. Each ships only with golden-set numbers.

### Streaming contract

Defined once in `api-types` and used by both sides:

```rust
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    Stage     { name: Stage },
    Token     { text: String },
    Citations { items: Vec<Citation> },   // resolved, so sent after the text
    Verdict   { label: Verdict },
    Done      { message_id: Uuid },
    Error     { code: ErrorCode, message: String },
}
```

Every stream ends with exactly one `Done` or `Error`. The server sends keep-alives. A client disconnect cancels generation, and the partial message is saved as `cancelled`. There is no token-level resume: the client reloads the message by ID.

---

## 7. Ingestion

1. The API streams the upload to object storage, enforcing the size cap **while reading**, checks the file signature, and computes a SHA-256.
2. In one transaction it inserts the document and its job, then returns `202`. If that fails, the stored file is removed.
3. A worker claims the job with a lease and renews it while working. A crashed worker's job becomes claimable when the lease expires.
4. `rag extract` runs as a **child process** with a time limit, and a memory limit except on Windows. PDF parsers handle hostile input, and a stuck thread cannot be killed but a process can.
5. Text is cleaned and split by page, by heading, then by an estimated token count. Headings are guessed from the text and kept with each chunk.
6. Embeddings are requested in batches, one batch at a time, and the correct document prefix.
7. One transaction replaces the document's chunks and marks it `ready`. Re-running a job is therefore safe.

A document with no extractable text becomes `failed` with a reason such as `no_text_found`, never `ready` with zero chunks. Jobs retry with backoff only for transient errors, then stop as `failed` and can be retried from the UI.

**URL sources:** allow only `http` and `https`; resolve DNS and reject private, loopback, link-local and metadata addresses; connect to the address that was checked, to defeat DNS rebinding; repeat the check on every redirect; cap size and time.

---

## 8. Security

| Area | Control |
|---|---|
| Passwords | argon2id |
| Sessions | Random 256-bit token; only its hash stored; cookie `HttpOnly`, `Secure`, `SameSite=Lax` |
| CSRF | `SameSite` plus an `Origin` check on every state-changing request |
| Authorization | Role checks in `services` |
| Other tenants' resources | 404, not 403, so existence is not confirmed |
| Model output | Markdown sanitized before rendering; remote images blocked, since an injected image URL can leak document text |
| Errors | problem+json with a code and request ID; details go to logs |
| Logs | IDs, counts and timings only; never document text, prompts or answers |
| Limits | Per-user request rate and concurrent-generation cap; per-tenant storage quota |
| Supply chain | `cargo deny` (advisories, licences), gitleaks, trivy |
| Unsafe code | `unsafe_code = "forbid"` in our crates; native libraries only in the extraction child process where possible |

**Privacy depends on configuration.** With Ollama or LM Studio, documents stay on your hardware. With a hosted model, questions and excerpts leave it. The UI must show which mode is active.

---

## 9. Observability and evaluation

`query_traces` records each stage: duration, token counts, chunk IDs, scores, and the prompt version. Given a message ID, one query shows whether retrieval missed the passage or synthesis ignored it. Those need opposite fixes.

`rag eval` talks to the system **over HTTP**, so the same golden set scores the Python prototype and the Rust version. Metrics:

- page-level recall@k and MRR
- citation precision (Rust only; the prototype's citations are just its retrieved pages)
- abstention rate on questions the documents cannot answer
- p50 and p95 time to first token and total time

---

## 10. Delivery

- **Image:** multi-stage; one runtime image with the `rag` binary, web assets and, if chosen, the PDFium library. Non-root.
- **Compose:** `postgres`, `migrate` (runs once), `serve`, `worker`. The model server stays on the host.
- **Health:** `/health/live` checks the process; `/health/ready` checks Postgres. Model status is reported separately, so a model outage does not take document management offline.
- **Migrations:** forward-only, using an owner role that `serve` and `worker` never use.
- **CI:** `cargo fmt --check`, `clippy -D warnings`, tests against real Postgres, wasm build, `cargo deny`, gitleaks, image build and scan.

---

### Self-hosting

- `docker compose up` on one machine is the primary deployment. Local disk is the default object store; S3 is optional.
- The first account becomes the owner. After that, sign-up is closed unless the owner opens it. Until then anyone who can reach the server can claim it, so create the owner before exposing it to a network.
- `Secure` cookies are not sent over plain HTTP, except to `localhost` in most browsers. Any other address needs TLS through a reverse proxy, which the install guide must cover.
- URL ingestion blocks private addresses by default. An operator may allowlist specific intranet hosts.
- No telemetry. The software contacts only the model server, storage and user-supplied URLs.
- Operators upgrade on their own schedule, so migrations must work from any released version, and release notes must flag any re-index.

---

## 11. Open questions

These are product decisions, not engineering ones:

1. **May users belong to several tenants?** The schema allows it; the first UI assumes one.
2. **When the verifier is unsure, show the answer with a warning or withhold it?** The design assumes a warning.
3. **Retention** of conversations and traces.
4. **Non-English documents?** Full-text search is configured for English.
