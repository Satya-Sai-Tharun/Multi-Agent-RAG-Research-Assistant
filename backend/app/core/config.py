"""
Typed application settings.

One Settings object, loaded once at import, validated by Pydantic. Nothing in the
codebase should read os.environ directly — add a field here instead so that a
misconfigured deploy fails loudly at startup rather than silently at request time.
"""
from __future__ import annotations

from enum import Enum
from functools import lru_cache
from typing import Literal

from pydantic import Field, PostgresDsn, field_validator, model_validator
from pydantic_settings import BaseSettings, SettingsConfigDict


class AppEnv(str, Enum):
    development = "development"
    staging = "staging"
    production = "production"


class Settings(BaseSettings):
    model_config = SettingsConfigDict(
        env_file=".env", env_file_encoding="utf-8", extra="ignore", case_sensitive=False
    )

    # ─── App ──────────────────────────────────────────────────────────────────
    app_name: str = "Multi-Agent RAG Research Assistant"
    app_version: str = "3.0.0"
    app_env: AppEnv = AppEnv.development
    debug: bool = False
    log_level: str = "INFO"
    log_format: Literal["console", "json"] = "console"

    # ─── Security ─────────────────────────────────────────────────────────────
    secret_key: str = Field(default="change-me-in-production", min_length=8)
    access_token_ttl_minutes: int = 30
    refresh_token_ttl_days: int = 14
    cors_origins: list[str] = ["http://localhost:3000"]

    # ─── Datastores ───────────────────────────────────────────────────────────
    database_url: PostgresDsn | str = "postgresql+asyncpg://rag:rag@localhost:5432/rag"
    redis_url: str = "redis://localhost:6379/0"

    # ─── LLM ──────────────────────────────────────────────────────────────────
    llm_provider: Literal["ollama", "lmstudio", "openai", "anthropic"] = "ollama"
    ollama_base_url: str = "http://localhost:11434"
    llm_model: str = "llama3.2:3b"
    planner_model: str = "llama3.2:1b"
    lmstudio_base_url: str = "http://localhost:1234"
    lmstudio_model: str = "local-model"
    openai_api_key: str | None = None
    anthropic_api_key: str | None = None

    llm_temperature: float = 0.05
    llm_num_ctx: int = 8192
    llm_max_tokens: int = 2048
    llm_timeout_seconds: float = 180.0

    # ─── Embeddings ───────────────────────────────────────────────────────────
    embedding_provider: Literal["ollama", "openai"] = "ollama"
    embedding_model: str = "nomic-embed-text"
    embedding_dim: int = 768
    embedding_batch_size: int = 16

    # ─── Storage ──────────────────────────────────────────────────────────────
    storage_backend: Literal["local", "s3"] = "local"
    storage_local_path: str = "./data/uploads"
    s3_bucket: str | None = None
    s3_region: str | None = None

    # ─── Retrieval ────────────────────────────────────────────────────────────
    chunk_size: int = 800
    chunk_overlap: int = 120
    top_k: int = 8
    rerank_top_n: int = 5
    hybrid_dense_weight: float = Field(default=0.7, ge=0.0, le=1.0)

    # ─── Limits ───────────────────────────────────────────────────────────────
    max_file_size_mb: int = 50
    rate_limit_queries_per_minute: int = 30

    @field_validator("cors_origins", mode="before")
    @classmethod
    def _split_origins(cls, v):
        if isinstance(v, str):
            return [o.strip() for o in v.split(",") if o.strip()]
        return v

    @model_validator(mode="after")
    def _validate_production_invariants(self):
        """Refuse to boot a production deploy with development defaults."""
        if self.app_env is not AppEnv.production:
            return self
        problems: list[str] = []
        if self.secret_key == "change-me-in-production":
            problems.append("SECRET_KEY is still the default value")
        if self.debug:
            problems.append("DEBUG must be false in production")
        if any(o.startswith("http://") for o in self.cors_origins):
            problems.append("CORS_ORIGINS contains a non-TLS origin")
        if self.llm_provider == "openai" and not self.openai_api_key:
            problems.append("LLM_PROVIDER=openai but OPENAI_API_KEY is unset")
        if self.storage_backend == "s3" and not self.s3_bucket:
            problems.append("STORAGE_BACKEND=s3 but S3_BUCKET is unset")
        if problems:
            raise ValueError("Invalid production configuration: " + "; ".join(problems))
        return self

    @property
    def is_production(self) -> bool:
        return self.app_env is AppEnv.production


@lru_cache(maxsize=1)
def get_settings() -> Settings:
    """Cached accessor. Override in tests via get_settings.cache_clear()."""
    return Settings()


settings = get_settings()
