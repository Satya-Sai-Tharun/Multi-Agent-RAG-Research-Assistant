# Multi-Agent RAG Research Assistant

Upload PDFs or web pages, ask questions, and get answers that point to their sources. Runs against local models through [Ollama](https://ollama.com), so documents can stay on your machine. Open source and self-hosted.

> **Status: prototype, being rewritten in Rust.** What runs today is a Python backend and a Next.js frontend. It has **no login and no access control**: run it on your own machine only, and do not expose it to a network. The Rust version is designed but not started.

| Document | Read it for |
|---|---|
| [`ARCHITECTURE.md`](./ARCHITECTURE.md) | Known limitations and the target design |
| [`AI_IMPLEMENTATION_PLAN.md`](./AI_IMPLEMENTATION_PLAN.md) | How the move to Rust works |
| [`ROADMAP.md`](./ROADMAP.md) | Current stage and what is next |
| [`AGENTS.md`](./AGENTS.md) | Contributing rules |

---

## How it works today

```
Next.js  ──►  FastAPI  ──►  Planner ──► Retriever ──► Synthesizer
                               │            │              │
                               └────────── Ollama ─────────┘
                                            │
                               in-memory index, saved to a file
```

1. **Ingestion** extracts text from a PDF or URL, splits it into chunks and embeds them.
2. **Planner** splits a complex question into up to three searches.
3. **Retriever** combines vector similarity with TF-IDF keyword matching.
4. **Synthesizer** streams an answer based on the retrieved chunks.

| | Today | Target |
|---|---|---|
| Backend | Python 3.12, FastAPI, LangGraph | Rust, axum |
| Frontend | Next.js 16, TypeScript, Tailwind | Rust, Leptos (WebAssembly) |
| Storage | In-memory NumPy index and pickle file | Postgres with pgvector |
| Models | Ollama | Ollama, LM Studio or OpenAI |
| Accounts | None | Tenants with row-level security |

---

## Run it

You need Python 3.12, Node.js 20.9 or newer, and Ollama running.

**1. Models**

```bash
ollama pull llama3.2:3b         # answers
ollama pull llama3.2:1b         # planning
ollama pull nomic-embed-text    # embeddings
```

**2. Backend**

```bash
cd backend
python -m venv .venv
source .venv/bin/activate       # Windows PowerShell: .venv\Scripts\Activate.ps1
pip install -r requirements.txt
uvicorn main:app --reload --port 8000
```

The API is at <http://localhost:8000>, with interactive docs at `/docs`.

**3. Frontend**, in a second terminal

```bash
cd frontend
npm ci
npm run dev
```

Open <http://localhost:3000>. To use another API address, set `NEXT_PUBLIC_API_URL` in `frontend/.env.local`.

**Docker:** `docker compose up` does not currently work, because the frontend image uses Node 18 and Next.js 16 needs 20.9 or newer.

### Settings

The defaults work without a file. To change them, create `backend/.env`:

```env
OLLAMA_BASE_URL=http://localhost:11434
LLM_MODEL=llama3.2:3b
PLANNER_MODEL=llama3.2:1b
EMBEDDING_MODEL=nomic-embed-text
CHUNK_SIZE=500        # characters
CHUNK_OVERLAP=50      # characters
TOP_K=8
```

`backend/.env.example` describes the unfinished `backend/app/` scaffold, not the running server, and some defaults differ. After changing `EMBEDDING_MODEL`, delete `backend/chroma_db/` and upload your documents again.

---

## API

| Method | Path | Purpose |
|---|---|---|
| `GET` | `/api/health` | Server and Ollama status |
| `POST` | `/api/upload` | Upload a PDF |
| `POST` | `/api/upload/url` | Add a web page |
| `POST` | `/api/query` | Ask a question; streams by default |
| `GET` | `/api/documents` | List documents |
| `GET` | `/api/documents/{doc_id}/status` | Ingestion status |
| `DELETE` | `/api/documents/{doc_id}` | Remove a document from the index |

---

## Known problems

The ones you are most likely to meet:

- **Restarting the backend empties the document list,** although the content stays searchable.
- **A scanned or damaged PDF shows as ready with 0 chunks.** There is no OCR.
- **Listed sources are everything retrieved,** not only what the answer used. Check them.
- **Deleting a document leaves the uploaded file** in `backend/uploads/`.

The full list is in [ARCHITECTURE.md §1](./ARCHITECTURE.md#1-limitations-today).

---

## Tests

```bash
cd backend
pip install -r requirements-dev.txt
pytest tests -q
```

These cover helpers, configuration and model providers. They do not cover the full question-answering path.

---

## Licence

[Apache-2.0](./LICENSE). The Python prototype depends on PyMuPDF, which is AGPL-3.0 or commercial, so distributing the two together, for example as a Docker image, must meet AGPL terms. See the [implementation plan](./AI_IMPLEMENTATION_PLAN.md#8-licence).
