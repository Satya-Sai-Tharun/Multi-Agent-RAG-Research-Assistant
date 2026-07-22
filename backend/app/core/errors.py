"""
Typed error hierarchy.

Every failure the API can produce is one of these. Handlers in app/api/errors.py
map them to RFC 7807 problem+json responses, so no raw exception text — which may
contain connection strings or file paths — ever reaches a client.
"""
from __future__ import annotations


class AppError(Exception):
    """Base for all application errors."""

    status_code: int = 500
    code: str = "internal_error"
    message: str = "An internal error occurred."

    def __init__(self, message: str | None = None, **context):
        self.message = message or self.message
        self.context = context
        super().__init__(self.message)

    def to_problem(self) -> dict:
        return {"type": f"about:blank#{self.code}", "title": self.code,
                "status": self.status_code, "detail": self.message}


# ─── 4xx ─────────────────────────────────────────────────────────────────────
class ValidationError(AppError):
    status_code, code, message = 422, "validation_error", "Request failed validation."


class NotFoundError(AppError):
    status_code, code, message = 404, "not_found", "Resource not found."


class AuthenticationError(AppError):
    status_code, code, message = 401, "unauthenticated", "Authentication required."


class AuthorizationError(AppError):
    status_code, code, message = 403, "forbidden", "You do not have access to this resource."


class TenantIsolationError(AuthorizationError):
    """Raised when a query would cross a tenant boundary. Always a bug — alert on it."""
    code, message = "tenant_isolation_violation", "Cross-tenant access denied."


class QuotaExceededError(AppError):
    status_code, code, message = 429, "quota_exceeded", "Rate limit or quota exceeded."


class PayloadTooLargeError(AppError):
    status_code, code, message = 413, "payload_too_large", "Uploaded file is too large."


class UnsupportedMediaTypeError(AppError):
    status_code, code, message = 415, "unsupported_media_type", "Unsupported file type."


# ─── 5xx / dependency failures ───────────────────────────────────────────────
class ProviderError(AppError):
    status_code, code, message = 502, "provider_error", "Upstream model provider failed."


class ProviderTimeoutError(ProviderError):
    status_code, code, message = 504, "provider_timeout", "Model provider timed out."


class IngestionError(AppError):
    status_code, code, message = 422, "ingestion_failed", "Document could not be processed."


class RetrievalError(AppError):
    status_code, code, message = 503, "retrieval_failed", "Document search is unavailable."
