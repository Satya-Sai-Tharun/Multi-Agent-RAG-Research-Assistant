# Backend — AGENTS.md

Scoped to `backend/`. Inherits [`../AGENTS.md`](../AGENTS.md); this file adds backend specifics and wins on conflict.

---

## Migration status

Two trees coexist:

| Tree | Status |
|---|---|
| `app/` | **Target.** All new code goes here. |
| `agents/` `api/` `core/` `db/` | **Legacy prototype.** Being ported module-by-module, then deleted. |

Porting a module means: move it into the layered structure, inject its dependencies instead of importing singletons, add tests, then **delete the original**. Leaving both is how a migration stalls for a year.

Do not add features to the legacy tree. If you need to touch it, port it first.

---

## Layer rules

```
api/  →  services/  →  agents/  →  providers/
              ↓
         repositories/  →  db/
                    ↘
                     domain/   (imported by everyone, imports nobody)
```

**`api/`** — HTTP only. Parse, validate, delegate, serialize, set status codes. A route body should read as five lines of plumbing. If there is an `if` in a route that isn't about HTTP, it belongs in a service.

**`services/`** — Use cases. Owns transaction boundaries and authorization decisions. Knows nothing about `Request`, `Response`, or SQL dialects.

**`agents/`** — Reasoning and prompting. See [`app/agents/AGENTS.md`](./app/agents/AGENTS.md).

**`providers/`** — Adapters to the outside world. See [`app/providers/AGENTS.md`](./app/providers/AGENTS.md).

**`repositories/`** — Persistence. Every method takes `tenant_id` as a required kwarg.

**`domain/`** — Pure dataclasses and rules. Zero imports from other layers. If you cannot construct a domain object in a test without a database, it is not a domain object.

---

## Configuration

All settings live in `app/core/config.py`. **Never read `os.environ` outside that file.** Add a typed field instead.

`Settings` validates production invariants at import — a prod deploy with the default `SECRET_KEY`, `DEBUG=true`, a plaintext CORS origin, or a provider configured without its key **fails to boot**. This is intentional. Crashing at startup is cheap; discovering it from a security report is not.

When adding a setting: add the field, add it to `.env.example` with a comment, and document any production constraint in the validator.

---

## Async discipline

The whole stack is async. Two rules:

**Never block the event loop.** PDF parsing, embedding math and file I/O are CPU- or disk-bound. Wrap them:

```python
pages = await asyncio.to_thread(extract_pdf, path)
```

One synchronous `fitz.open()` on a 200-page PDF stalls every concurrent request on that worker.

**Parallelise independent I/O.** Sub-query retrieval, batch embedding, multi-document fetches:

```python
results = await asyncio.gather(*(retrieve(q) for q in plan.sub_queries))
```

The current retriever loops sequentially over sub-queries, so a 3-hop question costs 3× what it should.

---

## Long-running work goes to the queue

`BackgroundTasks` is not durable. It dies with the worker, so a deploy mid-ingestion silently strands the document in `processing` forever.

Anything that can exceed ~2 seconds — ingestion, re-indexing, bulk delete — goes to the worker queue with retries, backoff, and a dead-letter path. The API's job is to enqueue and return a job ID the client can poll.

---

## Errors

```python
from app.core.errors import NotFoundError, TenantIsolationError

doc = await repo.get(tenant_id=ctx.tenant_id, document_id=doc_id)
if doc is None:
    raise NotFoundError("Document not found.")   # not 403 — don't confirm existence
```

- Raise typed errors from `app.core.errors`; handlers map them to problem+json.
- Messages are for users. Diagnostics go in the log with the request ID.
- Return 404, not 403, for another tenant's resource. A 403 confirms the ID exists.
- `TenantIsolationError` means a bug got past review. **Alert on it in production.**
- Never `except Exception: pass`. If a failure is genuinely ignorable, log at warning and say why in a comment.

---

## Logging

```python
from app.core.logging import get_logger
logger = get_logger(__name__)

logger.info("Ingestion complete: doc=%s chunks=%d", doc.id, count)
```

- Lazy `%s` formatting, not f-strings — the argument isn't rendered if the level is disabled.
- Request ID, tenant ID and user ID are bound by middleware; do not pass them manually.
- **Never log document text, prompts containing user content, credentials or full embeddings.** Log IDs, counts and scores.
- `print` is not logging.

---

## Database

- SQLAlchemy 2.0 async + Alembic. Every schema change is a reversible migration.
- Row-level security on all tenant tables; the session sets `SET LOCAL app.tenant_id` per transaction.
- Index for the query you actually run: HNSW for vectors, GIN for full-text, btree on `(tenant_id, document_id)`.
- No `pickle`. Ever. `pickle.load` on a file an attacker can influence is remote code execution, and the legacy store does exactly this.

---

## Dependencies

- Pin Python to **3.12**. The current Dockerfile uses 3.14, which is ahead of stable support for parts of this stack.
- Add a dependency only when it earns its place. Remove unused ones — `ollama` is declared but unused; only `httpx` is.
- Separate `requirements.txt` from `requirements-dev.txt`.
- Multi-stage Docker build, non-root user, `HEALTHCHECK`, pinned base digest.

---

## Testing

```bash
pytest tests/unit -q                 # no network, no docker
pytest tests/integration -q          # testcontainers Postgres
pytest --cov=app --cov-report=term-missing
```

- Fake providers, not mocked HTTP. `FakeLLMProvider` returns scripted responses; that is the whole point of the Protocol.
- Every repository gets a two-tenant test proving isolation.
- `tests/test_agents.py` in the legacy tree has 6 of 8 tests failing on stale imports. Port it or delete it; do not leave it red.
