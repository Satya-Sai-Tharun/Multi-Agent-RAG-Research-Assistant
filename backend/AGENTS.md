# Backend (Python): frozen

Scoped to `backend/`. Inherits [`../AGENTS.md`](../AGENTS.md).

This directory is the working prototype. It stays only as the behaviour reference and quality baseline for the Rust server, and is deleted at the end of [stage 3](../ROADMAP.md).

| Tree | State |
|---|---|
| `main.py`, `agents/`, `api/`, `core/`, `db/` | **The running server** |
| `app/` | Unfinished scaffold; nothing in the running server imports it. Will not be completed. |

## Allowed changes

- Fixes needed for reliable baseline measurements
- Fixes that prevent data loss or exposure
- Dependency security updates

No features, refactoring, or porting from the old tree into `app/`.

Every fix starts with a failing test. After a behaviour change, record the golden-set baseline again; otherwise Rust is compared with something that no longer exists.

## Traps

- **Run from `backend/`.** Imports and data paths are relative to it.
- **Importing has side effects.** `core/config.py` creates directories and `db/vector_store.py` loads the index at import. In tests, set `CHROMA_PERSIST_DIR` and `UPLOAD_DIR` to temporary paths first.
- **`chroma_db/` is not ChromaDB.** It holds a pickle of the in-memory index. Never load one from an untrusted source.
- **Two configs exist.** `core/config.py` is live. `app/core/config.py` and `.env.example` belong to the scaffold and have different defaults.
- **`CHUNK_SIZE` counts characters,** not tokens.
- **Errors are swallowed** in the retriever and in PDF and URL extraction. An empty result may be a failure; check the logs.
- **The `app/` providers do not retry,** despite the decorator. See ARCHITECTURE.md §1, item 5.
- **Some `.pyc` files are tracked,** so running the code can make git look dirty. Do not commit them.

## Commands

```bash
pip install -r requirements-dev.txt
uvicorn main:app --reload
ruff check app tests
mypy app
pytest tests -q
```

## What carries over to Rust

| Keep | Leave behind |
|---|---|
| Prompt wording, as a starting point | Module-level singletons |
| Error categories in `app/core/errors.py` | Weighted score blending |
| Production checks in `app/core/config.py` | Dedup on a text prefix |
| Per-component scores in `app/domain/models.py` | Exceptions turned into empty lists |
| Embedding dimension check | HyDE text inside sub-queries |
