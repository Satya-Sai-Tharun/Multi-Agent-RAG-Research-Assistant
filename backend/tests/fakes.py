"""
Test doubles satisfying the provider Protocols.

These exist so agent tests never touch the network. If a test needs to monkeypatch
httpx, the dependency injection has been bypassed somewhere — fix that instead of
reaching for a mock.
"""
from __future__ import annotations

from collections.abc import AsyncIterator, Sequence

from app.providers.llm.base import CompletionRequest, CompletionResponse, Usage


class FakeLLMProvider:
    """Returns scripted responses in order; repeats the last one when exhausted."""

    name = "fake"

    def __init__(self, responses: Sequence[str] | None = None):
        self._responses = list(responses or ["fake response"])
        self.calls: list[CompletionRequest] = []

    def _next(self) -> str:
        idx = min(len(self.calls) - 1, len(self._responses) - 1)
        return self._responses[idx]

    async def complete(self, req: CompletionRequest) -> CompletionResponse:
        self.calls.append(req)
        return CompletionResponse(text=self._next(), model="fake", usage=Usage(1, 1))

    async def stream(self, req: CompletionRequest) -> AsyncIterator[str]:
        self.calls.append(req)
        for token in self._next().split(" "):
            yield token + " "

    async def health(self) -> bool:
        return True

    async def close(self) -> None:
        return None


class FakeEmbeddingProvider:
    """Deterministic hash-based vectors — stable across runs, no network."""

    name = "fake"

    def __init__(self, dim: int = 8):
        self.dim = dim
        self.model = "fake-embed"

    def _vec(self, text: str) -> list[float]:
        h = abs(hash(text))
        return [((h >> (i * 4)) & 0xF) / 15.0 for i in range(self.dim)]

    async def embed_documents(self, texts: Sequence[str]) -> list[list[float]]:
        return [self._vec(t) for t in texts]

    async def embed_query(self, text: str) -> list[float]:
        return self._vec(text)

    async def close(self) -> None:
        return None
