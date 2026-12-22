# AGENTS.md

Working rules for AI agents and engineers in this repository.

| Path | Guide | State |
|---|---|---|
| `backend/` | [`backend/AGENTS.md`](./backend/AGENTS.md) | Python, frozen |
| `frontend/` | [`frontend/AGENTS.md`](./frontend/AGENTS.md) | Next.js, maintenance only |
| `crates/` | this file | Rust target; so far accounts, tenancy, ingestion and `rag eval`; it cannot answer questions yet |

A scoped guide wins over this one for its subtree.

Before starting, read [`ROADMAP.md`](./ROADMAP.md) for the current stage. Before a non-trivial change, read [`ARCHITECTURE.md`](./ARCHITECTURE.md). For migration work, read [`AI_IMPLEMENTATION_PLAN.md`](./AI_IMPLEMENTATION_PLAN.md).

---

## What this is

A research assistant that answers questions about private documents, with citations to specific pages. It is open source and self-hosted, and is moving from Python and Next.js to Rust.

1. An ungrounded answer is worse than no answer.
2. Cross-tenant leakage is existential.

---

## Where code goes

- **New features:** `crates/`.
- **`backend/`:** only fixes needed for the baseline or to prevent data loss. Do not extend `backend/app/`; it will be deleted, not finished.
- **`frontend/`:** only what is needed to work with the new API.

If a request conflicts with this, say so before writing code.

---

## Non-negotiables

Breaking one of these blocks a merge.

**1. No secrets or user data in git.** No `.env`, uploads or indexes. Test and evaluation documents must be public or synthetic. This repository has already leaked three résumés.

**2. Tenant data is reached only through `TenantTx`.** `TenantContext` comes from a verified session or a claimed job, never from request input. Do not expose the pool, add a public constructor, or move a tenant table to `SystemDb` to get around a compile error.

**3. A failure is never an empty result.** Do not turn an error into `[]`, `None` or a default. "Search is down" and "nothing matched" must look different to the user.

**4. Generated text is never evidence.** HyDE output, planner output and earlier answers must not appear as source material in a synthesis prompt.

**5. Every citation resolves** to a stored chunk the user can open. Drop markers that do not.

**6. Retrieval and prompt changes come with numbers.** Report golden-set results before and after.

**7. Clients get typed errors.** No internal error text in responses. No document text, prompts or answers in logs.

**8. No transaction is held across a model call.**

---

## Rust conventions

- Layers: `api → services → pipeline → providers`, and `services → db`. Never upward.
- `unsafe_code = "forbid"`. Clippy runs with warnings as errors.
- No `unwrap` or `expect` outside tests and startup code.
- Do not discard a `Result` with `let _ =` without a comment explaining why.
- CPU-heavy or blocking work goes to `spawn_blocking`; untrusted parsing goes to the child process.
- Bound every fan-out and give every external call a timeout.
- Retry only transport errors, timeouts, 429 and 5xx. Make sure the retry wraps the error it is meant to catch; the Python providers got this wrong.
- Prefer `sqlx::query!` so queries are checked at compile time. Run `cargo sqlx prepare` after changing one.
- Read environment variables only in `config.rs`.
- No trait with one implementation, no crate for one caller, no configuration for a value that never changes.
- A new dependency needs a reason in the commit message.

---

## Tests

| Kind | Covers | Uses |
|---|---|---|
| Unit | Chunking, fusion, token budget, citation parsing, planner fallback | No network |
| Integration | SQL, RLS, jobs, HTTP routes | Real Postgres; local stub model server |
| Browser | Sign in → upload → ask → open citation | Full stack |
| Eval | Retrieval and answer quality | Golden set, real model |

- A bug fix starts with a failing test.
- Every new tenant table gets the isolation tests: add it to `TENANT_TABLES` in `crates/server/src/db/tests.rs`, or a test fails.
- Test failure paths: timeout, malformed model output, disconnect mid-stream, worker killed mid-job.
- Never report a check you did not run.

---

## Commands

Today:

```bash
# Backend, from backend/ in a virtual environment
pip install -r requirements-dev.txt
uvicorn main:app --reload
ruff check app tests && mypy app && pytest tests -q

# Frontend, from frontend/ (Node 20.9 or newer)
npm ci
npm run dev
npm run lint && npm run build

# Rust, from the repository root
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                        # needs DATABASE_URL, see below
cargo run -p server -- eval --label my-run    # see evals/README.md
cargo run -p server -- migrate
cargo run -p server -- serve
cargo run -p server -- worker                 # ingests documents; needs the model server
```

The Rust tests need a Postgres superuser; sqlx creates and drops a database per test:

```bash
docker run -d --name rag-test-pg -e POSTGRES_PASSWORD=test -p 127.0.0.1:55432:5432 pgvector/pgvector:pg17
export DATABASE_URL=postgres://postgres:test@127.0.0.1:55432/postgres
```

After changing a `query!`, regenerate `.sqlx` and commit it (`cargo install sqlx-cli --no-default-features --features postgres,rustls`):

```bash
export DATABASE_URL=postgres://postgres:test@127.0.0.1:55432/rag
cargo sqlx database create && cargo sqlx migrate run && cargo sqlx prepare --workspace
```

| Variable | Used by | Meaning |
|---|---|---|
| `RAG_OWNER_DATABASE_URL` | `migrate` | A superuser. Never give it to `serve` |
| `RAG_APP_DATABASE_URL` | all three | User `rag_app`. `migrate` sets its password from this URL |
| `RAG_SYSTEM_DATABASE_URL` | all three | User `rag_system`, same rule |
| `RAG_LISTEN` | `serve` | Default `127.0.0.1:8080` |
| `RAG_PUBLIC_URL` | `serve` | Address in the browser, default `http://localhost:8080`. Must be https unless local |
| `RAG_DATA_DIR` | `serve`, `worker` | Stored files, default `data`. Both must use the same folder |
| `RAG_MODEL_URL` | `worker` | OpenAI-compatible server, default Ollama at `http://localhost:11434/v1` |
| `RAG_MODEL_API_KEY` | `worker` | Only for servers that need one |
| `RAG_EMBEDDING_MODEL` | `worker` | Default `nomic-embed-text`. Must give 768 dimensions |
| `RAG_URL_ALLOWED_HOSTS` | `worker` | Comma-separated private hosts that URL sources may reach. Default none |

---

## Working style

- Read the code before changing it, and trace every caller.
- Prefer deleting to adding.
- One concern per commit, with a conventional prefix (`feat:`, `fix:`, `refactor:`, `docs:`, `test:`, `chore:`).
- Update docs in the same commit. Describe what exists as existing and what is planned as planned.
- Ask when a choice is about the product: retention, quotas, showing or withholding a weak answer.
- Rewriting git history or force-pushing always needs explicit approval.

---

## Definition of done

- [ ] Tests written and passing, with negative tests for anything touching access
- [ ] Tenant data reached only through `TenantTx`
- [ ] Errors typed; nothing sensitive in responses or logs
- [ ] Golden-set results attached if retrieval or prompts changed
- [ ] Migration included if the schema changed, and tested from the previous version
- [ ] Docs updated
- [ ] Replaced code deleted
