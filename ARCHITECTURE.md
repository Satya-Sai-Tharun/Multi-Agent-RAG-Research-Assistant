# Architecture

How the system works, what is planned, and what is missing.

- **Status:** the Rust server and web app are built and have replaced the Python and Next.js prototype. Parts marked *planned* do not exist yet.
- **Companion docs:** [`AI_IMPLEMENTATION_PLAN.md`](./AI_IMPLEMENTATION_PLAN.md) (how we migrate), [`ROADMAP.md`](./ROADMAP.md) (order and exit criteria), [`AGENTS.md`](./AGENTS.md) (working rules).

The product promise is **grounded answers over private documents**. Two consequences decide most arguments below:

1. An ungrounded answer is worse than no answer.
2. Cross-tenant leakage is existential.

It ships as **open-source software that people host themselves**. One installation serves one person or organisation; a tenant is a workspace inside it. There is no billing, hosted service or managed GPU capacity to design for.

---

## 1. Limitations today

### Answers

- **A citation is checked for existence, not for support.** The server removes markers that match no passage, but does not test whether the passage supports the sentence. A verifier using the answer model [was measured](./evals/README.md) and rejected too many correct answers.
- **Quality is measured on a small, clean, synthetic corpus** of 70 pages. See [`evals/`](./evals/README.md) for the numbers and their limits.
- **Long conversations can get a wrong "not found".** Seen twice, cause unknown.
- **No reranker and no evidence threshold.** The best eight passages always go to the model, however weak they are. Both [were measured](./evals/README.md) in stage 5 and not kept.

### Documents

- No OCR: scanned pages fail with `no_text_found`.
- Tables lose their structure, headings are guessed, and some scripts (Telugu in our tests) cannot be extracted. See [`evals/extraction.md`](./evals/extraction.md).
- Word files lose headers, footers, footnotes and comments, and have no page numbers, so a citation shows the passage without a link.
- Full-text search uses English word forms.
- On Windows the extraction process has a time limit but no memory limit.

### Security and operation

- **No rate limit, storage quota or audit log.** One user can fill the disk or keep the model busy. Only the number of simultaneous answers and password checks is capped.
- **No backup, restore or upgrade guide,** and no release. Until the first release, migrations may change in place.
- No invitations: only the owner account exists.
- Changing the embedding model means uploading everything again. There is no re-index command.
- The layout is made for desktop screens; on a phone the sidebar leaves little room.
- Not tested with a real screen reader, nor in Firefox or Safari.
- Old commits with three résumé PDFs were removed from `dev` and `main` on 2026-12-22, but GitHub still serves them through pull requests 1 to 3.

### What the prototype taught

The Python version failed in ways a line-by-line translation would have kept: errors shown as "nothing found", unreadable files marked ready, text invented by the planner used as evidence, prompts longer than the context window, "citations" that listed everything retrieved, and no access control. The rules in [`AGENTS.md`](./AGENTS.md) exist because of these. The full list is in the git history of this file.

---

## 2. System

```
 Browser
 ┌─────────────────────────┐
 │ Leptos app (WebAssembly)│
 └───────────┬─────────────┘
             │ same origin: static files, JSON, SSE, session cookie
 ┌───────────▼───────────────────────────────────────────┐
 │ rag serve            axum                             │
 │   api → services → pipeline → providers               │
 │              └───→ db                                 │
 └──────┬───────────────────────┬────────────────┬───────┘
        │                       │                │
 ┌──────▼─────────────┐  ┌──────▼───────┐  ┌─────▼──────────────┐
 │ Postgres + pgvector│  │ Files        │  │ Model server       │
 │ data · vectors     │  │ on disk      │  │ OpenAI-compatible: │
 │ full text · jobs   │  │              │  │ Ollama, LM Studio, │
 │ traces · RLS       │  │              │  │ OpenAI             │
 └──────▲─────────────┘  └──────▲───────┘  └─────▲──────────────┘
        │                       │                │
 ┌──────┴───────────────────────┴────────────────┴───────┐
 │ rag worker           same binary, separate process    │
 │   claim job → extract (child process) → chunk → embed │
 └───────────────────────────────────────────────────────┘
```

One Rust binary, `rag`, with subcommands `serve`, `worker`, `migrate`, `eval` and the internal `extract`. State lives in Postgres and one folder of files.

### Decisions

| Decision | Choice | Why | Reconsider when |
|---|---|---|---|
| Backend | Rust, axum, tokio, sqlx | Requested. The practical gains are compile-time enforcement of tenancy and pipeline states, CPU work that does not stall a shared event loop, and a single deployable. **Not faster answers:** model time dominates. | — |
| Frontend | Leptos, client-side rendered, served by `rag serve` | Requested. The app sits behind a login, so server rendering has no SEO value. Same origin removes CORS and allows `HttpOnly` cookies. It passed its [gate](./AI_IMPLEMENTATION_PLAN.md#stage-4-leptos-frontend). | — |
| Orchestration | Plain async functions | The pipeline is a straight line. A graph framework adds state plumbing and nothing else. | Runs must pause and resume across processes |
| Queue | Postgres table, `FOR UPDATE SKIP LOCKED` | Enqueue commits in the same transaction as the document row. No Redis to run. | Queue load measurably affects queries |
| Planner | None | Measured on the golden set: no better answers, about twice the time. HyDE, a search with text the model invents, was not tried in Rust; it needs the same extra model call. | A larger corpus shows a gain |
| Vectors | pgvector, **exact scan per tenant first** | Exact search has perfect recall and no filtering surprises. | Measured p95 exceeds budget; then HNSW (section 5) |
| Model access | One OpenAI-compatible client | Ollama, LM Studio and OpenAI all speak it. Replaces three hand-written clients. | A required provider does not |
| Browser auth | Opaque session cookie, hash stored in Postgres | Revocable immediately, no refresh rotation, no token in JavaScript | Third-party clients need delegated access |
| Observability | `tracing` JSON logs plus a `query_traces` table | One SQL query explains a bad answer | Multiple services need correlating; then OpenTelemetry |

**Dropped from the previous design:** Redis, arq/Celery, LangGraph, LangChain, JWT with refresh rotation, and a class per model vendor.

---

## 3. Workspace

```
Cargo.toml              workspace, shared versions and lints
crates/
├── server/             the `rag` binary
│   └── src/
│       ├── main.rs     subcommands, wiring
│       ├── config.rs   typed settings; the only place env vars are read
│       ├── error.rs    AppError → problem+json
│       ├── api/        axum routes, extractors, SSE framing
│       ├── services/   use cases, authorization, transaction boundaries
│       ├── pipeline/   search, synthesize, prompts
│       ├── ingest/     extract, chunk, fetch URLs, job loop
│       ├── eval/       golden-set client
│       ├── providers/  chat and embeddings, files
│       └── db/         TenantTx, SystemDb, repository functions
└── web/                the Leptos app, built by trunk
e2e/                    browser test
migrations/             SQL, run by `rag migrate`
evals/                  golden set (synthetic or public documents only) and results
```

Two crates because there are two compile targets. Layers inside `server` are modules; split one into a crate only when build times or a second consumer demand it.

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
messages      (id, tenant_id, conversation_id, position, role, content,
               status,                                 -- complete | cancelled | failed
               verdict, created_at)                    -- cited | uncited | not_found
citations     (tenant_id, message_id, marker, chunk_id, document_id, document_name, page, quote)
query_traces  (id, tenant_id, message_id, stage, duration_ms, detail jsonb)
```

- `jobs` holds IDs only, because the worker reads it across tenants. The application role may add a job for its own tenant, in the same transaction as the document, and cannot read the queue. A finished or failed job is deleted; `documents` holds the outcome.
- A stored file is named by tenant and document ID, so no path is stored.
- `citations.quote` stores a snapshot, so an old answer stays checkable after a re-index. Deleting a document deletes its chunks, stored file and quotes.
- `embedding_model` is stored per chunk. Changing models means a full re-index: old and new vectors are not comparable, yet similarity scores would still look plausible.

### Search

- **Dense:** cosine distance over the tenant's chunks.
- **Sparse:** Postgres full text. Terms are combined with OR; the default AND parsing returns nothing for long questions.
- **Fusion:** reciprocal rank fusion, `Σ 1 / (60 + rank)`. It uses ranks, so score scales do not matter.

Start with a B-tree index on `(tenant_id, document_id)` and an exact vector scan. When a real tenant exceeds the latency budget, add HNSW **with** `hnsw.iterative_scan`: a plain HNSW search filters after the index scan, so a small tenant in a large table can get fewer results than requested, or none. Compare recall with exact search before switching.

---

## 6. Query pipeline

```
question + the user's last three questions
      │
   Search ─────── vector + keyword, for the question and, in a follow-up,
      │           for the previous question and this one together
   Fuse ───────── reciprocal rank fusion
      │
   Nothing? ───── yes ──► "not in your documents"
      │ no
   Select ─────── best 8 passages that fit the token budget
      │
   Synthesize ─── stream tokens; check each [n] as it arrives, drop those that match nothing
      │
   Persist message, citations, traces
```

Rules:

- **Only passages are evidence.** Earlier questions are given to the model as context; earlier answers never are, because they are generated text.
- **Errors are not empty results.** "Nothing matched" and "search failed" are different types and different messages.
- **Count tokens.** Budget = context window − output reserve − instructions − questions. Passages are added in rank order until it is full. Ollama's OpenAI-compatible endpoint takes its context size from server or model configuration, not from the request, so `RAG_CONTEXT_TOKENS` must match it.
- **Retrieved text is untrusted.** It goes in a delimited data block, never in instructions. Delimiters reduce prompt injection but do not prevent it, so the pipeline has no tools and no side effects to hijack.
- **Say so when there is no source.** An answer without a valid citation gets the verdict `uncited`, and the app shows a warning.
- **Every extra step must earn its place.** Each costs latency. The planner did not, and was removed.

A reranker, an evidence threshold, a verifier and a planner [were measured](./evals/README.md) and none was kept. If one is tried again: a second, broader search must happen **before** generation (afterwards the user has already read the answer), and a verifier labels the answer but never rewrites it.

### Streaming contract

`POST /api/ask` answers with server-sent events. Each `data:` line is JSON with a `type`:

| `type` | Fields | When |
|---|---|---|
| `started` | `conversation_id` | First |
| `stage` | `name`: `searching` or `answering` | At each stage |
| `token` | `text` | Many times |
| `citations` | `items`: marker, document, page, quote | After the text |
| `done` | `message_id`, `verdict` | Last, on success |
| `error` | `code`, `message` | Last, on failure |

Every stream ends with exactly one `done` or `error`; a client must treat a stream that ends without either as failed. A client disconnect cancels generation, and the partial message is saved as `cancelled`. There is no token-level resume: the client reloads the conversation.

---

## 7. Ingestion

1. The API streams the upload to disk, enforcing the size cap **while reading**, checks that the content fits the kind its name gives, and computes a SHA-256.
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
| Model output | Markdown without raw HTML, script links or images, since an injected image URL can leak document text. A content security policy blocks foreign scripts and requests as a second line of defence |
| Uploaded files | Only PDFs are served back. A stored web page is never served, because its scripts would run with the user's session |
| Errors | problem+json with a code and request ID; details go to logs |
| Logs | IDs, counts and timings only; never document text, prompts or answers |
| Limits | Cap on simultaneous answers and password checks. *Planned:* request rate per user, storage quota per tenant |
| Supply chain | `cargo deny` (advisories, licences), gitleaks, trivy in CI |
| Unsafe code | `unsafe_code = "forbid"` in our crates; native libraries only in the extraction child process where possible |

**Privacy depends on configuration.** With Ollama or LM Studio, documents stay on your hardware. With a hosted model, questions and excerpts leave it. The UI must show which mode is active.

---

## 9. Observability and evaluation

`query_traces` records each stage: duration, token counts, chunk IDs, scores, and the prompt version. Given a message ID, `GET /api/messages/{id}/trace` shows whether retrieval missed the passage or synthesis ignored it. Those need opposite fixes.

`rag eval` talks to the system **over HTTP**, so it measures what a browser gets. Metrics:

- page-level recall@k and MRR
- answer accuracy by expected keywords
- abstention rate on questions the documents cannot answer
- p50 and p95 time to first token and total time

---

## 10. Delivery

- **Image:** one, with the `rag` program and the web app. No shell, non-root.
- **Compose:** `postgres`, `migrate` (runs once), `server`, `worker`. The model server stays on the host.
- **Health:** `/health/live` checks the process; `/health/ready` checks Postgres. Model status is reported separately, so a model outage does not take document management offline.
- **Migrations:** forward-only, using an owner role that `serve` and `worker` never use.
- **CI:** `cargo fmt --check`, `clippy -D warnings`, tests against real Postgres, `cargo deny`, web app build, browser test, gitleaks, image build and scan.

### Self-hosting

- `docker compose up` on one machine is the primary deployment.
- The first account becomes the owner. After that, sign-up is closed unless the owner opens it. Until then anyone who can reach the server can claim it, so create the owner before exposing it to a network.
- `Secure` cookies are not sent over plain HTTP, except to `localhost` in most browsers. Any other address needs TLS through a reverse proxy, see the [README](./README.md#reaching-it-from-other-machines).
- URL ingestion blocks private addresses by default. An operator may allowlist specific intranet hosts.
- No telemetry. The software contacts only the model server, storage and user-supplied URLs.
- *Planned, from the first release:* operators upgrade on their own schedule, so migrations must work from any released version, and release notes must flag any re-index.

---

## 11. Open questions

These are product decisions, not engineering ones:

1. **May users belong to several tenants?** The schema allows it; the first UI assumes one.
2. **When the verifier is unsure, show the answer with a warning or withhold it?** Today an answer without a source gets a warning.
3. **Retention** of conversations and traces.
4. **Non-English documents?** Full-text search is configured for English.
