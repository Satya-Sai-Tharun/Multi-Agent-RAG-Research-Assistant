# AGENTS.md

Operating guide for AI agents and engineers working in this repository.

Scoped guides override this file for their subtree:

| Path | Guide |
|---|---|
| `backend/` | [`backend/AGENTS.md`](./backend/AGENTS.md) |
| `backend/app/agents/` | [`backend/app/agents/AGENTS.md`](./backend/app/agents/AGENTS.md) |
| `backend/app/providers/` | [`backend/app/providers/AGENTS.md`](./backend/app/providers/AGENTS.md) |
| `frontend/` | [`frontend/AGENTS.md`](./frontend/AGENTS.md) |

Read [`ARCHITECTURE.md`](./ARCHITECTURE.md) before any non-trivial change. Read [`ROADMAP.md`](./ROADMAP.md) before starting new work — it says what phase we are in and what is deliberately deferred.

---

## What this is

A multi-tenant RAG research assistant. Users upload documents and ask questions; the system answers with citations traceable to specific pages.

The product promise is **grounded answers over private documents**. Two consequences follow, and they decide most arguments:

1. An ungrounded answer is worse than no answer. Confident fabrication destroys the reason to use this over a chatbot.
2. Cross-tenant leakage is existential. Not a bug — an end-of-company event.

Optimise for those two before anything else.

---

## Repository map

```
├── ARCHITECTURE.md       target design + current-state analysis
├── ROADMAP.md            phased plan with exit criteria
├── AGENTS.md             this file
├── backend/
│   ├── app/              target structure (see backend/AGENTS.md)
│   ├── agents/ api/ core/ db/    ← legacy prototype, being migrated
│   └── tests/
├── frontend/             Next.js App Router
└── docker-compose.yml
```

**The repo is mid-migration.** `backend/app/` is the target structure; the flat `backend/agents|api|core|db/` packages are the working prototype. New code goes in `app/`. Do not add features to the legacy tree — port the module you need, then delete the original.

---

## Non-negotiables

These are not style preferences. Violating any of them is a blocking review comment.

### 1. Never commit secrets or user data

`.env`, uploaded documents, and vector indexes are gitignored. If you find yourself adding an exception, stop — you are about to leak something. This repo already leaked a `.env` and three résumés once; see ARCHITECTURE.md §10.

### 2. Every data access is tenant-scoped

Repository methods take `tenant_id` as a **required keyword argument**. No defaults, no `Optional`, no "the caller will remember."

```python
# Right
async def search(self, *, tenant_id: UUID, query: str, top_k: int = 8) -> list[ScoredChunk]: ...

# Wrong — makes leakage possible by omission
async def search(self, query: str, tenant_id: UUID | None = None): ...
```

`tenant_id` comes from the verified access token via `current_tenant()`. **Never** from a request body, query parameter or header. A client-supplied tenant ID is an IDOR vulnerability wearing a parameter name.

### 3. Agents do not perform I/O

Agents receive providers through their constructor. No agent imports `httpx`, a database session, or a concrete provider.

```python
# Right
class RetrieverAgent:
    def __init__(self, embeddings: EmbeddingProvider, store: VectorStore): ...

# Wrong — untestable, unswappable
from app.providers.embeddings.ollama import OllamaEmbeddingProvider
```

### 4. Errors are typed

Raise from `app.core.errors`. Never let a raw exception reach a client — `str(exc)` leaks connection strings and paths. Never `except Exception: pass`.

### 5. Retrieval changes require measurement

Any change to chunking, embedding, search, reranking or prompts must report golden-set metrics before and after. "It seems better in my testing" is not evidence. Retrieval quality is the product; changing it blind is changing the product blind.

### 6. Layer boundaries hold

`api → services → agents → providers`, and `services → repositories`. Downward only. If a route imports an agent, or anything calls a `_private` method across a layer (as `routes.py` currently does with `synthesizer_agent._extract_citations`), that is the bug — fix the seam, don't route around it.

---

## Working rules

**Read before writing.** This codebase has non-obvious history — a NumPy vector store chosen for Python 3.14 compatibility, an `.env` that contradicts `config.py` defaults. Understand why something is the way it is before replacing it.

**Prefer deleting to adding.** The fastest way to improve this codebase right now is removing the legacy tree after porting, not layering more on top.

**Small, coherent commits.** One concern each. Conventional commits: `feat:`, `fix:`, `refactor:`, `docs:`, `test:`, `chore:`.

**Update docs in the same commit as the change.** A `ROADMAP.md` describing work that shipped three weeks ago is worse than no roadmap — it teaches people not to trust the docs.

**Ask when the choice is the product's, not the code's.** Retention windows, quota tiers, whether to fail closed or degrade — those are decisions for a human. Guessing and building is more expensive than asking.

---

## Testing

| Layer | Tool | Rule |
|---|---|---|
| Unit | pytest | Pure functions and agents with fake providers. Fast, no network. |
| Integration | pytest + testcontainers | Real Postgres/pgvector. Migrations run. |
| E2E | Playwright | Upload → query → citation, against a live stack. |
| Eval | golden-set runner | Recall@k, MRR, groundedness, citation precision. |

Rules:

- **Run the suite before you trust it.** `backend/tests/test_agents.py` has 6 of 8 tests failing on stale imports right now — it drifted because nobody ran it. Fixing it is Phase 0.
- Never mock what you own. Inject a fake provider instead of monkeypatching HTTP.
- Every bug fix starts with a failing test that reproduces it.
- Tenant isolation gets explicit tests: tenant A must not read, query, or delete tenant B's documents. Write the negative test.

```bash
cd backend
pytest tests/unit -q                    # fast, no deps
pytest tests/integration -q             # needs docker
pytest --cov=app --cov-report=term-missing
```

---

## Commands

```bash
# Backend
cd backend
python -m venv .venv && source .venv/bin/activate
pip install -r requirements-dev.txt     # requirements.txt + pytest/ruff/mypy
cp .env.example .env                    # then fill in
uvicorn app.main:app --reload           # target entrypoint
ruff check app tests && mypy app        # same commands CI runs, see .github/workflows/ci.yml

# Frontend
cd frontend
npm install
npm run dev
npm run lint

# Full stack
docker compose up --build
```

---

## Definition of done

A change is done when all of these are true:

- [ ] Tests written and passing, including a negative test if it touches authorization
- [ ] Tenant scoping verified — no repository call without an explicit `tenant_id`
- [ ] Typed errors, no leaked internals in any response
- [ ] Structured logs with request context; no `print`
- [ ] Golden-set metrics reported if retrieval or prompts changed
- [ ] Docs updated in the same commit
- [ ] No secrets, fixtures containing real user data, or new gitignore exceptions
- [ ] Migration included and reversible if the schema changed
