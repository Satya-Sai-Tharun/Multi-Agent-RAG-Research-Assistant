"""Tests for the new app/ scaffold. These must stay green."""
from __future__ import annotations

import pytest

from app.core.config import Settings
from app.core.errors import AppError, AuthenticationError, TenantIsolationError
from app.core.tenancy import current_tenant
from app.providers.llm.base import CompletionRequest, LLMProvider
from app.providers.storage.local import LocalObjectStorage
from tests.fakes import FakeEmbeddingProvider, FakeLLMProvider


class TestSettings:
    def test_production_rejects_default_secret(self):
        with pytest.raises(ValueError, match="SECRET_KEY"):
            Settings(app_env="production", secret_key="change-me-in-production",
                     _env_file=None)

    def test_production_rejects_debug(self):
        with pytest.raises(ValueError, match="DEBUG"):
            Settings(app_env="production", secret_key="x" * 48, debug=True,
                     cors_origins=["https://app.example.com"], _env_file=None)

    def test_production_rejects_plaintext_origin(self):
        with pytest.raises(ValueError, match="non-TLS"):
            Settings(app_env="production", secret_key="x" * 48,
                     cors_origins=["http://app.example.com"], _env_file=None)

    def test_valid_production_config_accepted(self):
        s = Settings(app_env="production", secret_key="x" * 48, debug=False,
                     cors_origins=["https://app.example.com"], _env_file=None)
        assert s.is_production

    def test_development_tolerates_defaults(self):
        assert Settings(app_env="development", _env_file=None).is_production is False

    def test_cors_origins_accepts_comma_string(self):
        s = Settings(cors_origins="http://a.test, http://b.test", _env_file=None)
        assert s.cors_origins == ["http://a.test", "http://b.test"]


class TestErrors:
    def test_hierarchy_and_status_codes(self):
        assert issubclass(TenantIsolationError, AppError)
        assert TenantIsolationError().status_code == 403
        assert AuthenticationError().status_code == 401

    def test_problem_json_shape(self):
        problem = TenantIsolationError().to_problem()
        assert problem["status"] == 403
        assert problem["title"] == "tenant_isolation_violation"


class TestTenancy:
    def test_current_tenant_raises_when_unbound(self):
        """Must never return None — a null tenant is how data leaks."""
        with pytest.raises(AuthenticationError):
            current_tenant()


class TestLocalStorage:
    def test_rejects_path_traversal(self, tmp_path):
        store = LocalObjectStorage(root=str(tmp_path))
        with pytest.raises(ValueError, match="escapes root"):
            store._path("../../../etc/passwd")

    @pytest.mark.asyncio
    async def test_roundtrip(self, tmp_path):
        store = LocalObjectStorage(root=str(tmp_path))
        key = "tenants/t1/documents/d1/a.pdf"
        await store.put(key, b"hello")
        assert await store.get(key) == b"hello"
        await store.delete(key)


class TestFakes:
    def test_fake_llm_satisfies_protocol(self):
        assert isinstance(FakeLLMProvider(), LLMProvider)

    @pytest.mark.asyncio
    async def test_fake_llm_scripts_responses(self):
        llm = FakeLLMProvider(responses=["first", "second"])
        assert (await llm.complete(CompletionRequest(prompt="a"))).text == "first"
        assert (await llm.complete(CompletionRequest(prompt="b"))).text == "second"
        # exhausted -> repeats last, so tests never fail on call-count drift
        assert (await llm.complete(CompletionRequest(prompt="c"))).text == "second"

    @pytest.mark.asyncio
    async def test_fake_embeddings_are_deterministic(self):
        emb = FakeEmbeddingProvider(dim=8)
        assert await emb.embed_query("x") == await emb.embed_query("x")
        assert len(await emb.embed_query("x")) == 8
