"""Embedding provider selection."""
from __future__ import annotations

from app.core.config import settings
from app.core.errors import ProviderError
from app.providers.embeddings.base import EmbeddingProvider

_instance: EmbeddingProvider | None = None


def get_embedding_provider() -> EmbeddingProvider:
    global _instance
    if _instance is None:
        if settings.embedding_provider == "ollama":
            from app.providers.embeddings.ollama import OllamaEmbeddingProvider
            _instance = OllamaEmbeddingProvider()
        else:
            raise ProviderError(
                f"Unsupported EMBEDDING_PROVIDER '{settings.embedding_provider}'."
            )
    return _instance


def reset_embedding_provider() -> None:
    global _instance
    _instance = None
