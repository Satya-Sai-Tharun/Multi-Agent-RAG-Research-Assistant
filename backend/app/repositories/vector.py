"""
Vector store contract + the pgvector implementation target.

Why replace the pickle store: the current NumpyVectorStore holds every embedding
in one process's RAM, rewrites the entire pickle on each upsert, refits the TF-IDF
matrix over the whole corpus on every write, and cannot be shared across replicas.
It is a fine experiment and an impossible product.

pgvector gives ACID writes, HNSW indexing, tenant filtering pushed into SQL, and
one datastore to back up instead of two.
"""
from __future__ import annotations

from collections.abc import Sequence
from typing import Protocol, runtime_checkable
from uuid import UUID

from app.domain.models import Chunk, ScoredChunk


@runtime_checkable
class VectorStore(Protocol):
    async def upsert(
        self, *, tenant_id: UUID, document_id: UUID,
        chunks: Sequence[Chunk], embeddings: Sequence[Sequence[float]],
    ) -> int: ...

    async def search(
        self, *, tenant_id: UUID, query_text: str, query_embedding: Sequence[float],
        top_k: int = 8, document_ids: Sequence[UUID] | None = None,
    ) -> list[ScoredChunk]:
        """
        Hybrid dense + sparse search, scoped to one tenant.

        tenant_id is a required keyword argument on every method in this Protocol
        by design — it is impossible to call this API without stating whose data
        you are reading, and implementations must push the filter into the query
        rather than filtering after the fact.
        """
        ...

    async def delete_document(self, *, tenant_id: UUID, document_id: UUID) -> int: ...

    async def count(self, *, tenant_id: UUID) -> int: ...


class PgVectorStore:
    """
    Postgres + pgvector implementation.

    Target schema (see app/db/migrations):

        CREATE EXTENSION IF NOT EXISTS vector;
        CREATE EXTENSION IF NOT EXISTS pg_trgm;

        CREATE TABLE chunks (
            id          uuid PRIMARY KEY,
            tenant_id   uuid NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
            document_id uuid NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
            ordinal     int  NOT NULL,
            page        int,
            text        text NOT NULL,
            token_count int  NOT NULL DEFAULT 0,
            metadata    jsonb NOT NULL DEFAULT '{}',
            embedding   vector(768) NOT NULL,
            tsv         tsvector GENERATED ALWAYS AS (to_tsvector('english', text)) STORED
        );

        CREATE INDEX chunks_embedding_idx ON chunks
            USING hnsw (embedding vector_cosine_ops) WITH (m = 16, ef_construction = 64);
        CREATE INDEX chunks_tsv_idx    ON chunks USING gin (tsv);
        CREATE INDEX chunks_tenant_idx ON chunks (tenant_id, document_id);

        ALTER TABLE chunks ENABLE ROW LEVEL SECURITY;
        CREATE POLICY chunks_tenant_isolation ON chunks
            USING (tenant_id = current_setting('app.tenant_id')::uuid);

    Hybrid ranking uses reciprocal rank fusion over the dense (cosine) and sparse
    (ts_rank) result sets rather than a weighted sum of raw scores — RRF is scale-free,
    so it does not need re-tuning when the embedding model changes.
    """

    def __init__(self, session_factory):
        self._session_factory = session_factory

    async def upsert(self, *, tenant_id, document_id, chunks, embeddings) -> int:
        raise NotImplementedError("ROADMAP Phase 1: implement against SQLAlchemy async session.")

    async def search(self, *, tenant_id, query_text, query_embedding,
                     top_k=8, document_ids=None) -> list[ScoredChunk]:
        raise NotImplementedError("ROADMAP Phase 1.")

    async def delete_document(self, *, tenant_id, document_id) -> int:
        raise NotImplementedError("ROADMAP Phase 1.")

    async def count(self, *, tenant_id) -> int:
        raise NotImplementedError("ROADMAP Phase 1.")
