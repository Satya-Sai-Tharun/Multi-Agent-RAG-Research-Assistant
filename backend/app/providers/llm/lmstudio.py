"""
LM Studio implementation of LLMProvider.

LM Studio exposes an OpenAI-compatible REST server (chat completions, model
listing) on localhost, so this talks to it directly over httpx rather than
pulling in the `openai` SDK — no vendor package, no API key, just a base URL
pointed at wherever LM Studio's local server is running.

Docs: https://lmstudio.ai/docs/app/api
"""
from __future__ import annotations

import json
import time
from collections.abc import AsyncIterator

import httpx
from tenacity import retry, retry_if_exception_type, stop_after_attempt, wait_exponential

from app.core.config import settings
from app.core.errors import ProviderError, ProviderTimeoutError
from app.core.logging import get_logger
from app.providers.llm.base import CompletionRequest, CompletionResponse, Usage

logger = get_logger(__name__)


class LMStudioLLMProvider:
    name = "lmstudio"

    def __init__(self, base_url: str | None = None, default_model: str | None = None):
        self._base_url = (base_url or settings.lmstudio_base_url).rstrip("/")
        self._default_model = default_model or settings.lmstudio_model
        self._client = httpx.AsyncClient(timeout=settings.llm_timeout_seconds)

    def _payload(self, req: CompletionRequest, *, stream: bool) -> dict:
        payload: dict = {
            "model": req.model or self._default_model,
            "messages": [{"role": "user", "content": req.prompt}],
            "temperature": req.temperature,
            "max_tokens": req.max_tokens,
            "stream": stream,
        }
        if req.stop:
            payload["stop"] = list(req.stop)
        if req.json_mode:
            # Supported by most models LM Studio serves via llama.cpp's server;
            # models that don't understand it simply ignore the field.
            payload["response_format"] = {"type": "json_object"}
        return payload

    @retry(
        stop=stop_after_attempt(3),
        wait=wait_exponential(multiplier=1, min=1, max=8),
        retry=retry_if_exception_type((httpx.TransportError, httpx.HTTPStatusError)),
        reraise=True,
    )
    async def complete(self, req: CompletionRequest) -> CompletionResponse:
        model = req.model or self._default_model
        started = time.perf_counter()
        try:
            resp = await self._client.post(
                f"{self._base_url}/v1/chat/completions", json=self._payload(req, stream=False)
            )
            resp.raise_for_status()
        except httpx.TimeoutException as exc:
            raise ProviderTimeoutError(
                f"LM Studio timed out after {settings.llm_timeout_seconds}s"
            ) from exc
        except httpx.HTTPError as exc:
            raise ProviderError(f"LM Studio request failed: {type(exc).__name__}") from exc

        data = resp.json()
        choice = (data.get("choices") or [{}])[0]
        usage = data.get("usage") or {}
        return CompletionResponse(
            text=choice.get("message", {}).get("content", "") or "",
            model=data.get("model", model),
            usage=Usage(
                prompt_tokens=usage.get("prompt_tokens", 0),
                completion_tokens=usage.get("completion_tokens", 0),
            ),
            latency_ms=(time.perf_counter() - started) * 1000,
        )

    async def stream(self, req: CompletionRequest) -> AsyncIterator[str]:
        try:
            async with self._client.stream(
                "POST",
                f"{self._base_url}/v1/chat/completions",
                json=self._payload(req, stream=True),
                timeout=None,
            ) as resp:
                resp.raise_for_status()
                async for line in resp.aiter_lines():
                    if not line.startswith("data:"):
                        continue
                    data_str = line[len("data:"):].strip()
                    if data_str == "[DONE]":
                        return
                    try:
                        chunk = json.loads(data_str)
                    except json.JSONDecodeError:
                        continue
                    delta = (chunk.get("choices") or [{}])[0].get("delta", {})
                    if token := delta.get("content"):
                        yield token
        except httpx.TimeoutException as exc:
            raise ProviderTimeoutError(
                f"LM Studio stream timed out after {settings.llm_timeout_seconds}s"
            ) from exc
        except httpx.HTTPError as exc:
            raise ProviderError(f"LM Studio stream failed: {type(exc).__name__}") from exc

    async def health(self) -> bool:
        try:
            resp = await self._client.get(f"{self._base_url}/v1/models", timeout=5.0)
            return resp.status_code == 200
        except httpx.HTTPError:
            return False

    async def list_models(self) -> list[str]:
        try:
            resp = await self._client.get(f"{self._base_url}/v1/models", timeout=5.0)
            resp.raise_for_status()
            return [m["id"] for m in resp.json().get("data", [])]
        except httpx.HTTPError:
            return []

    async def close(self) -> None:
        await self._client.aclose()
