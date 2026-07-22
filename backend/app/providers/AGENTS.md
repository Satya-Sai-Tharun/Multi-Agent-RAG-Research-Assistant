# Providers — AGENTS.md

Scoped to `backend/app/providers/`. Inherits [`../../AGENTS.md`](../../AGENTS.md).

Everything that talks to the outside world lives here. Nothing else in the codebase may.

---

## Structure

```
providers/
├── llm/          base.py · ollama.py · lmstudio.py · openai.py · registry.py
├── embeddings/   base.py · ollama.py · registry.py
└── storage/      base.py · local.py · s3.py · registry.py
```

Each family follows the same shape:

- **`base.py`** — the `Protocol` plus its request/response dataclasses. The contract.
- **`<vendor>.py`** — one implementation. Knows about exactly one vendor.
- **`registry.py`** — config-driven selection, plus cross-cutting decorators.

---

## Rules

### The Protocol is the contract

Callers depend on `base.py` and nothing else. If you find yourself importing `OllamaLLMProvider` outside `providers/llm/`, the design has been broken.

Adding a capability means adding it to the Protocol and implementing it everywhere — not adding a method to one provider and type-checking for it at the call site.

### Normalize errors at the boundary

Vendor exceptions never escape this directory. `httpx.HTTPError`, `openai.APIError` and friends all become `ProviderError` / `ProviderTimeoutError`.

```python
except httpx.TimeoutException as exc:
    raise ProviderTimeoutError(f"Ollama timed out after {timeout}s") from exc
except httpx.HTTPError as exc:
    raise ProviderError(f"Ollama request failed: {type(exc).__name__}") from exc
```

Note `type(exc).__name__` rather than `str(exc)`: vendor error strings routinely embed URLs, keys and request bodies, and these messages travel toward users. Keep the detail in the log, not the message.

Without normalization, every caller ends up importing `httpx` to catch its exceptions, and the abstraction is gone.

### Retry only what is retryable

Retry with exponential backoff and jitter on transport errors, timeouts, 429 and 5xx. **Never** retry 400, 401, 403 or 422 — the request is wrong and will be wrong again, so you have turned one failure into three.

### Cross-cutting concerns are decorators

Caching, budget guards and circuit breakers wrap providers; they are not baked into them. See `CachingLLMProvider` in `llm/registry.py`.

This is why the legacy `OllamaClient` needed replacing: it fused HTTP, retries, caching and options-building into one class, so caching could not be tested, disabled or reused for a second vendor.

Caching rule: only cache `temperature < 0.2`. Above that the caller wants variety and a cached response is wrong, not merely stale. **Never cache streams.**

### Providers are stateless per request

Config at construction, everything else in the request object. No mutable instance state between calls — providers are shared singletons across concurrent requests, so instance state is a data race and a cross-tenant leak waiting to happen.

### Log timing and tokens, never content

Record latency, model, and token counts. Never log prompts or completions — they contain user document content, and this is a privacy product.

---

## Adding a provider

1. Implement the Protocol in `<family>/<vendor>.py`. Import the vendor SDK **inside** `__init__`, not at module top, so an uninstalled optional dependency does not break imports for everyone.
2. Register a builder in `registry.py`.
3. Add config fields to `core/config.py` and `.env.example`, including a production invariant (e.g. provider selected but key unset must fail at boot).
4. Write contract tests that run against **every** registered provider — same inputs, same shape out. Skip via marker when credentials are absent.
5. Document cost, rate limits and context window in the class docstring.

---

## Embeddings: the dimension trap

Changing `EMBEDDING_MODEL` changes the vector space. Existing embeddings become meaningless — not degraded, *meaningless*, since they are points in a different geometry. Cosine similarity still returns confident-looking numbers, which is what makes this failure so nasty: retrieval quality silently collapses while everything appears healthy.

`OllamaEmbeddingProvider` therefore validates returned dimension against `EMBEDDING_DIM` and raises rather than storing a mismatched vector.

Store the model name and dimension alongside every chunk. Changing the model requires a full re-index, gated behind an explicit migration — never a silent config flip.

`embed_documents` and `embed_query` are separate methods because asymmetric and instruction-tuned models (nomic, e5, bge) need different prefixes per side. Conflating them costs recall quietly.

---

## Storage

Keys are tenant-prefixed: `tenants/{tenant_id}/documents/{doc_id}/{filename}`.

The prefix comes first so bucket policies and lifecycle rules scope per tenant, and account deletion is one prefix delete rather than a table scan.

`LocalObjectStorage` is **development only** — with multiple API replicas, the instance that accepts an upload is rarely the one that runs the ingestion job. It still guards against path traversal, because a crafted key must never escape the root even in dev.

---

## Testing

- Contract test suite parameterized over all registered providers.
- `FakeLLMProvider` with scripted responses lives in `tests/fakes.py` and is the default for all agent tests.
- Test the failure paths explicitly: timeout, 429, malformed body, empty embedding, dimension mismatch. These are the paths that run at 3am.
- No network in unit tests. Ever.
