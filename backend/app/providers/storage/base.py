"""
Object storage contract.

Uploads must not live on the API container's local disk in a multi-replica deploy:
the replica that accepts the upload is rarely the one that runs the ingestion job.
Local backend is for development only.
"""
from __future__ import annotations

from typing import BinaryIO, Protocol, runtime_checkable


@runtime_checkable
class ObjectStorage(Protocol):
    async def put(self, key: str, data: bytes, content_type: str = "application/octet-stream") -> str: ...

    async def get(self, key: str) -> bytes: ...

    async def open(self, key: str) -> BinaryIO: ...

    async def delete(self, key: str) -> None: ...

    async def presigned_url(self, key: str, expires_seconds: int = 900) -> str: ...


def tenant_key(tenant_id: str, doc_id: str, filename: str) -> str:
    """
    Canonical storage key. Tenant prefix is first so bucket policies and lifecycle
    rules can be scoped per tenant, and a whole tenant can be purged with one
    prefix delete on account closure (GDPR erasure).
    """
    return f"tenants/{tenant_id}/documents/{doc_id}/{filename}"
