"""
Domain model — pure data, zero I/O.

These types are the vocabulary shared by agents, services and repositories. They
do not know about HTTP, SQL or Ollama, which is what makes the agents unit-testable
without a running stack.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from datetime import datetime, timezone
from enum import Enum
from typing import Any
from uuid import UUID, uuid4


class DocumentStatus(str, Enum):
    pending = "pending"
    extracting = "extracting"
    chunking = "chunking"
    embedding = "embedding"
    ready = "ready"
    failed = "failed"


class SourceType(str, Enum):
    pdf = "pdf"
    url = "url"
    docx = "docx"
    text = "text"


@dataclass(slots=True)
class Document:
    id: UUID = field(default_factory=uuid4)
    tenant_id: UUID | None = None
    name: str = ""
    source_type: SourceType = SourceType.pdf
    source_uri: str = ""
    storage_key: str = ""
    content_hash: str = ""          # sha256 — dedupes re-uploads within a tenant
    status: DocumentStatus = DocumentStatus.pending
    chunk_count: int = 0
    page_count: int = 0
    error: str | None = None
    created_at: datetime = field(default_factory=lambda: datetime.now(timezone.utc))
    updated_at: datetime = field(default_factory=lambda: datetime.now(timezone.utc))


@dataclass(slots=True)
class Chunk:
    id: UUID = field(default_factory=uuid4)
    document_id: UUID | None = None
    tenant_id: UUID | None = None
    text: str = ""
    ordinal: int = 0
    page: int | None = None
    token_count: int = 0
    metadata: dict[str, Any] = field(default_factory=dict)


@dataclass(slots=True)
class ScoredChunk:
    """A chunk with the retrieval scores that surfaced it. Keeping the component
    scores (not just the blend) is what makes retrieval quality debuggable."""
    chunk: Chunk
    score: float = 0.0
    dense_score: float = 0.0
    sparse_score: float = 0.0
    rerank_score: float | None = None


@dataclass(slots=True)
class Citation:
    document_id: UUID
    document_name: str
    chunk_id: UUID
    page: int | None = None
    quote: str = ""
    score: float = 0.0


@dataclass(slots=True)
class QueryPlan:
    original_query: str
    sub_queries: list[str] = field(default_factory=list)
    hyde_documents: list[str] = field(default_factory=list)
    strategy: str = "broad"          # broad | deep
    is_multi_hop: bool = False
    needs_retrieval: bool = True     # False for greetings/meta questions — skip the pipeline


@dataclass(slots=True)
class Answer:
    text: str
    citations: list[Citation] = field(default_factory=list)
    groundedness: float | None = None   # 0-1, set by the verifier agent
    plan: QueryPlan | None = None
