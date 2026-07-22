"""
OpenAI implementation of LLMProvider.

Kept deliberately thin — the point is that agents never learn there is a second
provider. Requires: pip install openai
"""
from __future__ import annotations

import time
from collections.abc import AsyncIterator

from app.core.config import settings
from app.core.errors import ProviderError
from app.providers.llm.base import CompletionRequest, CompletionResponse, Usage


class OpenAILLMProvider:
    name = "openai"

    def __init__(self, api_key: str | None = None, default_model: str = "gpt-4o-mini"):
        try:
            from openai import AsyncOpenAI
        except ImportError as exc:  # pragma: no cover
            raise ProviderError("openai package not installed; pip install openai") from exc

        key = api_key or settings.openai_api_key
        if not key:
            raise ProviderError("OPENAI_API_KEY is not configured.")
        self._client = AsyncOpenAI(api_key=key)
        self._default_model = default_model

    async def complete(self, req: CompletionRequest) -> CompletionResponse:
        model = req.model or self._default_model
        started = time.perf_counter()
        kwargs: dict = {
            "model": model,
            "messages": [{"role": "user", "content": req.prompt}],
            "temperature": req.temperature,
            "max_tokens": req.max_tokens,
        }
        if req.stop:
            kwargs["stop"] = list(req.stop)
        if req.json_mode:
            kwargs["response_format"] = {"type": "json_object"}

        try:
            resp = await self._client.chat.completions.create(**kwargs)
        except Exception as exc:  # noqa: BLE001 - normalised to our error type
            raise ProviderError(f"OpenAI request failed: {type(exc).__name__}") from exc

        usage = resp.usage
        return CompletionResponse(
            text=resp.choices[0].message.content or "",
            model=model,
            usage=Usage(
                prompt_tokens=getattr(usage, "prompt_tokens", 0) or 0,
                completion_tokens=getattr(usage, "completion_tokens", 0) or 0,
            ),
            latency_ms=(time.perf_counter() - started) * 1000,
        )

    async def stream(self, req: CompletionRequest) -> AsyncIterator[str]:
        model = req.model or self._default_model
        try:
            stream = await self._client.chat.completions.create(
                model=model,
                messages=[{"role": "user", "content": req.prompt}],
                temperature=req.temperature,
                max_tokens=req.max_tokens,
                stream=True,
            )
            async for chunk in stream:
                if delta := chunk.choices[0].delta.content:
                    yield delta
        except Exception as exc:  # noqa: BLE001
            raise ProviderError(f"OpenAI stream failed: {type(exc).__name__}") from exc

    async def health(self) -> bool:
        try:
            await self._client.models.list()
            return True
        except Exception:  # noqa: BLE001
            return False

    async def close(self) -> None:
        await self._client.close()
