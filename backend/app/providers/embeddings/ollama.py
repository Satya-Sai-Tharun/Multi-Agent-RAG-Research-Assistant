"""Ollama embeddings with bounded concurrency."""
from __future__ import annotations

import asyncio
from collections.abc import Sequence

import httpx
from tenacity import retry, retry_if_exception_type, stop_after_attempt, wait_exponential

from app.core.config import settings
from app.core.errors import ProviderError
from app.core.logging import get_logger

logger = get_logger(__name__)


class OllamaEmbeddingProvider:
    name = "ollama"

    def __init__(self, base_url: str | None = None, model: str | None = None,
                 dim: int | None = None, concurrency: int = 4):
        self._base_url = (base_url or settings.ollama_base_url).rstrip("/")
        self.model = model or settings.embedding_model
        self.dim = dim or settings.embedding_dim
        self._client = httpx.AsyncClient(timeout=60.0)
        # Bounded, not sequential: the old code embedded strictly one at a time,
        # which made a 300-chunk PDF take minutes. Bounded concurrency keeps
        # throughput up without exhausting a laptop's memory.
        self._sem = asyncio.Semaphore(concurrency)

    @retry(
        stop=stop_after_attempt(3),
        wait=wait_exponential(multiplier=1, min=1, max=8),
        retry=retry_if_exception_type(httpx.TransportError),
        reraise=True,
    )
    async def _embed_one(self, text: str) -> list[float]:
        async with self._sem:
            try:
                resp = await self._client.post(
                    f"{self._base_url}/api/embeddings",
                    json={"model": self.model, "prompt": text},
                )
                resp.raise_for_status()
            except httpx.HTTPError as exc:
                raise ProviderError(f"Embedding failed: {type(exc).__name__}") from exc

        vec = resp.json().get("embedding", [])
        if not vec:
            raise ProviderError("Embedding provider returned an empty vector.")
        if len(vec) != self.dim:
            raise ProviderError(
                f"Embedding dim mismatch: model returned {len(vec)}, config says {self.dim}. "
                "Re-index required after changing embedding models."
            )
        return vec

    async def embed_documents(self, texts: Sequence[str]) -> list[list[float]]:
        if not texts:
            return []
        results = await asyncio.gather(*(self._embed_one(t) for t in texts))
        logger.info("Embedded %d chunks with %s", len(results), self.model)
        return list(results)

    async def embed_query(self, text: str) -> list[float]:
        return await self._embed_one(text)

    async def close(self) -> None:
        await self._client.aclose()
