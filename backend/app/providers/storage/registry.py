"""Storage backend selection."""
from __future__ import annotations

from app.core.config import settings
from app.core.errors import ProviderError
from app.providers.storage.base import ObjectStorage

_instance: ObjectStorage | None = None


def get_storage() -> ObjectStorage:
    global _instance
    if _instance is None:
        if settings.storage_backend == "local":
            from app.providers.storage.local import LocalObjectStorage
            _instance = LocalObjectStorage()
        elif settings.storage_backend == "s3":
            raise ProviderError("S3 storage backend not yet implemented (see ROADMAP Phase 2).")
        else:
            raise ProviderError(f"Unknown STORAGE_BACKEND '{settings.storage_backend}'.")
    return _instance
