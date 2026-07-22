"""
Tenant context.

Multi-tenancy is enforced in two independent layers, deliberately:
  1. This context object, set by auth middleware and required by every repository
     method — a repository call without a TenantContext is a programming error.
  2. Postgres row-level security keyed on the same tenant_id, so a repository bug
     still cannot leak another tenant's rows.

Never accept a tenant_id from a request body or query parameter. It comes from
the verified access token and nowhere else.
"""
from __future__ import annotations

from contextvars import ContextVar
from dataclasses import dataclass
from uuid import UUID

from app.core.errors import AuthenticationError


@dataclass(frozen=True, slots=True)
class TenantContext:
    tenant_id: UUID
    user_id: UUID
    role: str = "member"          # owner | admin | member | viewer

    @property
    def is_admin(self) -> bool:
        return self.role in ("owner", "admin")


_ctx: ContextVar[TenantContext | None] = ContextVar("tenant_context", default=None)


def set_tenant_context(ctx: TenantContext) -> None:
    _ctx.set(ctx)


def current_tenant() -> TenantContext:
    """Returns the active tenant context or raises. Never returns None."""
    ctx = _ctx.get()
    if ctx is None:
        raise AuthenticationError("No tenant context bound to this request.")
    return ctx
