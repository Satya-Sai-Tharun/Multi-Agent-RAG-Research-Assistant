"""
Embedding provider contract.

embed_documents and embed_query are separate methods on purpose: asymmetric models
(and instruction-tuned ones like nomic and e5) require different prefixes for the
two sides, and conflating them quietly degrades recall.
"""
from __future__ import annotations

from collections.abc import Sequence
from typing import Protocol, runtime_checkable


@runtime_checkable
class EmbeddingProvider(Protocol):
    name: str
    dim: int
    model: str

    async def embed_documents(self, texts: Sequence[str]) -> list[list[float]]: ...

    async def embed_query(self, text: str) -> list[float]: ...

    async def close(self) -> None: ...
