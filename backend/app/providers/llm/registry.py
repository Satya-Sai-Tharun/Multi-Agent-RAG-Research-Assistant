"""
Provider registry + cross-cutting decorators.

Composition happens here and only here:
    raw provider -> caching -> (future: budget guard, circuit breaker)
"""
from __future__ import annotations

import hashlib
from collections.abc import AsyncIterator, Callable

from cachetools import TTLCache

from app.core.config import settings
from app.core.errors import ProviderError
from app.core.logging import get_logger
from app.providers.llm.base import CompletionRequest, CompletionResponse, LLMProvider

logger = get_logger(__name__)

_BUILDERS: dict[str, Callable[[], LLMProvider]] = {}


def register(name: str) -> Callable[[Callable[[], LLMProvider]], Callable[[], LLMProvider]]:
    def deco(builder: Callable[[], LLMProvider]) -> Callable[[], LLMProvider]:
        _BUILDERS[name] = builder
        return builder
    return deco


@register("ollama")
def _build_ollama() -> LLMProvider:
    from app.providers.llm.ollama import OllamaLLMProvider
    return OllamaLLMProvider()


@register("lmstudio")
def _build_lmstudio() -> LLMProvider:
    from app.providers.llm.lmstudio import LMStudioLLMProvider
    return LMStudioLLMProvider()


@register("openai")
def _build_openai() -> LLMProvider:
    from app.providers.llm.openai import OpenAILLMProvider
    return OpenAILLMProvider()


class CachingLLMProvider:
    """
    Decorator that memoises deterministic completions.

    Only caches temperature < 0.2 — above that the caller wants variety, and
    returning a cached answer would be wrong rather than merely stale. Streaming
    is never cached; it passes straight through.
    """

    def __init__(self, inner: LLMProvider, maxsize: int = 512, ttl: int = 3600):
        self._inner = inner
        self._cache: TTLCache = TTLCache(maxsize=maxsize, ttl=ttl)
        self.name = f"cached:{inner.name}"

    @staticmethod
    def _key(req: CompletionRequest) -> str:
        raw = f"{req.model}|{req.temperature}|{req.max_tokens}|{req.json_mode}|{req.prompt}"
        return hashlib.sha256(raw.encode()).hexdigest()

    async def complete(self, req: CompletionRequest) -> CompletionResponse:
        cacheable = req.temperature < 0.2
        if cacheable:
            key = self._key(req)
            if hit := self._cache.get(key):
                logger.debug("LLM cache hit")
                return CompletionResponse(
                    text=hit.text, model=hit.model, usage=hit.usage,
                    latency_ms=0.0, cached=True,
                )
        resp = await self._inner.complete(req)
        if cacheable:
            self._cache[self._key(req)] = resp
        return resp

    def stream(self, req: CompletionRequest) -> AsyncIterator[str]:
        return self._inner.stream(req)

    async def health(self) -> bool:
        return await self._inner.health()

    async def close(self) -> None:
        await self._inner.close()


_instance: LLMProvider | None = None


def get_llm_provider() -> LLMProvider:
    """Process-wide singleton. Reset with reset_llm_provider() in tests."""
    global _instance
    if _instance is None:
        builder = _BUILDERS.get(settings.llm_provider)
        if builder is None:
            raise ProviderError(
                f"Unknown LLM_PROVIDER '{settings.llm_provider}'. "
                f"Available: {sorted(_BUILDERS)}"
            )
        _instance = CachingLLMProvider(builder())
        logger.info("LLM provider initialised: %s", _instance.name)
    return _instance


def reset_llm_provider() -> None:
    global _instance
    _instance = None
