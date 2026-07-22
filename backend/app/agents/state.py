"""
Agent graph state.

Explicit and typed. Every node declares what it reads and what it writes, and the
trace list accumulates a per-node record so a bad answer can be replayed and
attributed to the exact stage that produced it.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from typing import Annotated, Any, TypedDict
from uuid import UUID

from app.domain.models import Answer, Citation, QueryPlan, ScoredChunk


@dataclass(slots=True)
class NodeTrace:
    node: str
    duration_ms: float
    tokens_in: int = 0
    tokens_out: int = 0
    detail: dict[str, Any] = field(default_factory=dict)


def _append(left: list, right: list) -> list:
    """LangGraph reducer: nodes append to traces rather than overwrite."""
    return (left or []) + (right or [])


class GraphState(TypedDict, total=False):
    # ── Inputs ────────────────────────────────────────────────────────────────
    query: str
    tenant_id: UUID
    conversation_id: UUID | None
    document_ids: list[UUID] | None
    history: list[dict[str, str]]

    # ── Produced by planner ───────────────────────────────────────────────────
    plan: QueryPlan

    # ── Produced by retriever / reranker ──────────────────────────────────────
    candidates: list[ScoredChunk]
    context: list[ScoredChunk]

    # ── Produced by synthesizer / verifier ────────────────────────────────────
    answer: Answer
    citations: list[Citation]
    groundedness: float
    retry_count: int

    # ── Observability ─────────────────────────────────────────────────────────
    traces: Annotated[list[NodeTrace], _append]
    error: str | None
