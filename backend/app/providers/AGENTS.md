# Providers scaffold: do not extend

These clients have tests, but the running server uses `backend/core/ollama_client.py`. This directory is deleted in [stage 3](../../../ROADMAP.md).

## Known defects

- **Retries never happen.** `@retry` waits for `httpx` errors, but the method body converts them to `ProviderError` first.
- **The retry filter is too broad.** If it did work, it would also repeat 4xx responses other than 429.
- **`anthropic` and OpenAI embeddings** are accepted by the config but not implemented.
- **`embed_documents` and `embed_query` are identical.** `nomic-embed-text` needs a different prefix for each.
- **Streams have no timeout,** so a stalled model hangs the request.

## Rules for `crates/server/src/providers/`

- One OpenAI-compatible client covers Ollama, LM Studio and OpenAI. Differences are configuration.
- Classify the error first, retry second, convert last. Test by counting attempts.
- Never retry once a token has been sent to the user.
- Use a connect timeout, a time-to-first-token timeout and an idle timeout between tokens. A total timeout would cut off long answers.
- Vendor error text goes to the log, never to the client. It can contain URLs and keys.
- Log model, duration and token counts, not content.
- Reject embeddings of the wrong dimension. Changing the embedding model requires a full re-index.
- Storage keys start with the tenant ID, so erasing a tenant is one prefix delete.
- All outbound fetches of user-supplied URLs go through the SSRF-guarded fetcher.
