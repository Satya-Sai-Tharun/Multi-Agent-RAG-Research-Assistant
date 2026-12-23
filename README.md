# Multi-Agent RAG Research Assistant

Upload PDFs, Word files, text or Markdown, or add web pages. Ask questions, and get answers that link to the exact page or passage they came from. It works with local models through [Ollama](https://ollama.com), so documents can stay on your machine. Open source and self-hosted.

> **Status: under development, no release yet.** It is written entirely in Rust and replaced a Python and Next.js prototype. It has accounts and keeps each workspace's data separate, but there is no upgrade guide, backup guide or rate limiting yet. Until the first release a database may have to be recreated.

| Document | Read it for |
|---|---|
| [`ARCHITECTURE.md`](./ARCHITECTURE.md) | How it works and what is missing |
| [`evals/README.md`](./evals/README.md) | Measured answer quality |
| [`ROADMAP.md`](./ROADMAP.md) | Current stage and what is next |
| [`AI_IMPLEMENTATION_PLAN.md`](./AI_IMPLEMENTATION_PLAN.md) | The move to Rust |
| [`AGENTS.md`](./AGENTS.md) | Contributing rules, commands and tests |

---

## Run it

You need Docker, and Ollama running on the same machine.

**1. Models**

```bash
ollama pull llama3.2:3b         # answers
ollama pull nomic-embed-text    # search
```

**2. Passwords**

```bash
cp .env.example .env
```

Set the three passwords in `.env`. Each must be different and use only letters and digits, for example from `openssl rand -hex 24`.

**3. Start**

```bash
docker compose up --build -d
```

The first build takes several minutes. Then open <http://localhost:8080> and create the owner account. **Whoever opens a new server first can claim it,** so do this before letting anyone else reach it.

On Linux, Ollama listens only on `127.0.0.1` by default, which containers cannot reach. Set `OLLAMA_HOST` to an address they can, and keep that port closed to other machines.

### Reaching it from other machines

Port 8080 is open only to the machine it runs on. Put a reverse proxy with TLS in front of it and set `RAG_PUBLIC_URL` in `.env` to its `https://` address. Plain HTTP works only on `localhost`, because browsers do not send the session cookie otherwise.

### Other models

Any server with an OpenAI-compatible API works; the settings are in [`.env.example`](./.env.example). With a hosted model, your questions and excerpts of your documents are sent to its provider, and the app says so at the top of the page.

`RAG_CONTEXT_TOKENS` must match the context length your model server uses. Ollama silently cuts off longer prompts. The embedding model must produce 768 dimensions; after changing it, delete your documents and upload them again.

---

## How it works

1. **Ingestion:** a worker extracts the text page by page, splits it into chunks and stores them with their embeddings in Postgres.
2. **Search:** each question runs as a vector search and a keyword search, and the two rankings are merged.
3. **Answer:** the model gets only the best passages and must name one after each statement. References to passages that do not exist are removed.
4. **Check:** each citation shows the quoted text and opens the PDF at that page. An answer without any source is marked as unreliable.

| Part | Built with |
|---|---|
| Server and worker | Rust, axum, sqlx |
| Storage | Postgres 17 with pgvector; files on disk |
| Web app | Rust, Leptos (WebAssembly), served by the same program |

---

## Limits

- **A citation shows where to look, not that the answer is right.** The server checks that the passage exists, not that it supports the sentence.
- **No OCR.** Scanned pages fail with a message saying no text was found.
- **English works best.** Keyword search is set up for English, and Telugu text could not be extracted in [our tests](./evals/extraction.md).
- **PDF, Word (.docx), text and Markdown,** up to 50 MB each, and web pages by link. Text files must be UTF-8. Word headers, footers, footnotes and comments are not read.
- **One user per server for now.** There are no invitations yet.

The full list is in [ARCHITECTURE.md §1](./ARCHITECTURE.md#1-limitations-today).

---

## Licence

[Apache-2.0](./LICENSE).
