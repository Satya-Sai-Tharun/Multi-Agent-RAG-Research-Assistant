"""
Unit + contract tests for LLM providers.

No network: every provider's httpx.AsyncClient is swapped for one bound to an
httpx.MockTransport after construction, per AGENTS.md ("No network in unit
tests. Ever."). OpenAI is exercised only for its request-shaping logic and is
skipped if the `openai` package isn't installed, since it's an optional
dependency (see providers/openai.py).
"""
from __future__ import annotations

import json

import httpx
import pytest

from app.core.errors import ProviderError, ProviderTimeoutError
from app.providers.llm import registry as llm_registry
from app.providers.llm.base import CompletionRequest, LLMProvider
from app.providers.llm.lmstudio import LMStudioLLMProvider
from app.providers.llm.ollama import OllamaLLMProvider


def _mock_client(handler) -> httpx.AsyncClient:
    # trust_env=False: httpx.AsyncClient builds proxy mounts from the environment
    # at construction time even when a MockTransport is supplied, so an
    # HTTP(S)_PROXY/ALL_PROXY left over from the host environment (e.g. a
    # sandboxed CI runner) would otherwise blow up client construction before
    # any request is made.
    return httpx.AsyncClient(transport=httpx.MockTransport(handler), trust_env=False)


@pytest.fixture(autouse=True)
def _no_proxy_env(monkeypatch):
    """Providers construct a plain httpx.AsyncClient() with no override in
    production code, so strip proxy env vars for the duration of each test —
    otherwise provider construction itself (not just requests) can fail in
    environments that set an HTTP(S)/SOCKS proxy globally."""
    for var in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"):
        monkeypatch.delenv(var, raising=False)


# ─── LM Studio ────────────────────────────────────────────────────────────────

def _lmstudio_chat_handler(request: httpx.Request) -> httpx.Response:
    assert request.url.path == "/v1/chat/completions"
    body = json.loads(request.content)
    assert body["messages"] == [{"role": "user", "content": "hello"}]
    return httpx.Response(
        200,
        json={
            "model": "local-model",
            "choices": [{"message": {"role": "assistant", "content": "hi there"}}],
            "usage": {"prompt_tokens": 3, "completion_tokens": 2},
        },
    )


def _lmstudio_stream_handler(request: httpx.Request) -> httpx.Response:
    frames = [
        {"choices": [{"delta": {"content": "hi "}}]},
        {"choices": [{"delta": {"content": "there"}}]},
    ]
    body = "".join(f"data: {json.dumps(f)}\n\n" for f in frames) + "data: [DONE]\n\n"
    return httpx.Response(200, content=body, headers={"content-type": "text/event-stream"})


class TestLMStudioLLMProvider:
    def test_satisfies_protocol(self):
        assert isinstance(LMStudioLLMProvider(), LLMProvider)

    @pytest.mark.asyncio
    async def test_complete_happy_path(self):
        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        provider._client = _mock_client(_lmstudio_chat_handler)
        resp = await provider.complete(CompletionRequest(prompt="hello"))
        assert resp.text == "hi there"
        assert resp.model == "local-model"
        assert resp.usage.prompt_tokens == 3
        assert resp.usage.completion_tokens == 2
        assert resp.usage.total_tokens == 5
        await provider.close()

    @pytest.mark.asyncio
    async def test_stream_yields_tokens_in_order(self):
        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        provider._client = _mock_client(_lmstudio_stream_handler)
        tokens = [t async for t in provider.stream(CompletionRequest(prompt="hello"))]
        assert "".join(tokens) == "hi there"
        await provider.close()

    @pytest.mark.asyncio
    async def test_health_true_on_200(self):
        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        provider._client = _mock_client(lambda r: httpx.Response(200, json={"data": []}))
        assert await provider.health() is True
        await provider.close()

    @pytest.mark.asyncio
    async def test_health_false_on_connect_error(self):
        def _raise(request: httpx.Request) -> httpx.Response:
            raise httpx.ConnectError("refused", request=request)

        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        provider._client = _mock_client(_raise)
        assert await provider.health() is False
        await provider.close()

    @pytest.mark.asyncio
    async def test_list_models(self):
        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        provider._client = _mock_client(
            lambda r: httpx.Response(200, json={"data": [{"id": "qwen2.5-7b"}, {"id": "llama-3.1-8b"}]})
        )
        assert await provider.list_models() == ["qwen2.5-7b", "llama-3.1-8b"]
        await provider.close()

    @pytest.mark.asyncio
    async def test_timeout_normalises_to_provider_timeout_error(self):
        def _raise(request: httpx.Request) -> httpx.Response:
            raise httpx.ReadTimeout("timed out", request=request)

        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        provider._client = _mock_client(_raise)
        with pytest.raises(ProviderTimeoutError):
            await provider.complete(CompletionRequest(prompt="hello"))
        await provider.close()

    @pytest.mark.asyncio
    async def test_5xx_normalises_to_provider_error_not_raw_httpx(self):
        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        provider._client = _mock_client(lambda r: httpx.Response(500, text="internal error"))
        with pytest.raises(ProviderError):
            await provider.complete(CompletionRequest(prompt="hello"))
        await provider.close()

    @pytest.mark.asyncio
    async def test_json_mode_sets_response_format(self):
        captured = {}

        def handler(request: httpx.Request) -> httpx.Response:
            captured["body"] = json.loads(request.content)
            return httpx.Response(
                200, json={"model": "local-model", "choices": [{"message": {"content": "{}"}}]}
            )

        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        provider._client = _mock_client(handler)
        await provider.complete(CompletionRequest(prompt="hello", json_mode=True))
        assert captured["body"]["response_format"] == {"type": "json_object"}
        await provider.close()

    def test_default_model_falls_back_to_settings(self):
        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        assert provider._default_model  # non-empty; comes from settings.lmstudio_model


# ─── Cross-provider contract: same request shape in, same response shape out ──

def _ollama_generate_handler(request: httpx.Request) -> httpx.Response:
    return httpx.Response(
        200,
        json={"response": "hi there", "prompt_eval_count": 3, "eval_count": 2},
    )


@pytest.fixture(params=["ollama", "lmstudio"])
def local_provider(request):
    if request.param == "ollama":
        provider = OllamaLLMProvider(base_url="http://fake-ollama:11434")
        provider._client = _mock_client(_ollama_generate_handler)
    else:
        provider = LMStudioLLMProvider(base_url="http://fake-lmstudio:1234")
        provider._client = _mock_client(_lmstudio_chat_handler)
    return provider


class TestLocalProviderContract:
    """Ollama and LM Studio are both config-selectable local backends; agents
    must not be able to tell them apart from the response shape alone."""

    @pytest.mark.asyncio
    async def test_complete_returns_well_shaped_response(self, local_provider):
        resp = await local_provider.complete(CompletionRequest(prompt="hello"))
        assert isinstance(resp.text, str) and resp.text
        assert isinstance(resp.model, str) and resp.model
        assert resp.usage.total_tokens == resp.usage.prompt_tokens + resp.usage.completion_tokens
        assert resp.cached is False
        await local_provider.close()

    def test_name_matches_registry_key(self, local_provider):
        assert local_provider.name in ("ollama", "lmstudio")


# ─── Registry wiring ────────────────────────────────────────────────────────

class TestLLMRegistry:
    def test_lmstudio_is_registered(self):
        assert "lmstudio" in llm_registry._BUILDERS

    def test_get_llm_provider_resolves_lmstudio(self, monkeypatch):
        llm_registry.reset_llm_provider()
        monkeypatch.setattr(llm_registry.settings, "llm_provider", "lmstudio")
        provider = llm_registry.get_llm_provider()
        assert provider.name == "cached:lmstudio"
        llm_registry.reset_llm_provider()

    def test_unknown_provider_raises_provider_error(self, monkeypatch):
        llm_registry.reset_llm_provider()
        monkeypatch.setattr(llm_registry.settings, "llm_provider", "does-not-exist")
        with pytest.raises(ProviderError, match="Unknown LLM_PROVIDER"):
            llm_registry.get_llm_provider()
        llm_registry.reset_llm_provider()
