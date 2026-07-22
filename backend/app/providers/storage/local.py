"""Local filesystem storage — development only."""
from __future__ import annotations

import asyncio
from pathlib import Path
from typing import BinaryIO

from app.core.config import settings
from app.core.errors import NotFoundError


class LocalObjectStorage:
    def __init__(self, root: str | None = None):
        self._root = Path(root or settings.storage_local_path).resolve()
        self._root.mkdir(parents=True, exist_ok=True)

    def _path(self, key: str) -> Path:
        target = (self._root / key).resolve()
        # Path traversal guard: a crafted key must never escape the root.
        if not target.is_relative_to(self._root):
            raise ValueError(f"Storage key escapes root: {key!r}")
        return target

    async def put(self, key: str, data: bytes, content_type: str = "application/octet-stream") -> str:
        path = self._path(key)
        path.parent.mkdir(parents=True, exist_ok=True)
        await asyncio.to_thread(path.write_bytes, data)
        return key

    async def get(self, key: str) -> bytes:
        path = self._path(key)
        if not path.exists():
            raise NotFoundError(f"Object not found: {key}")
        return await asyncio.to_thread(path.read_bytes)

    async def open(self, key: str) -> BinaryIO:
        path = self._path(key)
        if not path.exists():
            raise NotFoundError(f"Object not found: {key}")
        return path.open("rb")

    async def delete(self, key: str) -> None:
        path = self._path(key)
        if path.exists():
            await asyncio.to_thread(path.unlink)

    async def presigned_url(self, key: str, expires_seconds: int = 900) -> str:
        raise NotImplementedError("Local storage does not support presigned URLs; use S3.")
