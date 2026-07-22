"""Ollama implementation of LLMProvider."""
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


class OllamaLLMProvider:
    name = "ollama"

    def __init__(self, base_url: str | None = None, default_model: str | None = None):
        self._base_url = (base_url or settings.ollama_base_url).rstrip("/")
        self._default_model = default_model or settings.llm_model
        self._client = httpx.AsyncClient(timeout=settings.llm_timeout_seconds)

    def _options(self, req: CompletionRequest) -> dict:
        return {
            "temperature": req.temperature,
            "num_predict": req.max_tokens,
            "num_ctx": settings.llm_num_ctx,
            "stop": list(req.stop) or None,
        }

    @retry(
        stop=stop_after_attempt(3),
        wait=wait_exponential(multiplier=1, min=1, max=8),
        retry=retry_if_exception_type((httpx.TransportError, httpx.HTTPStatusError)),
        reraise=True,
    )
    async def complete(self, req: CompletionRequest) -> CompletionResponse:
        model = req.model or self._default_model
        payload = {
            "model": model,
            "prompt": req.prompt,
            "stream": False,
            "options": self._options(req),
        }
        if req.json_mode:
            payload["format"] = "json"

        started = time.perf_counter()
        try:
            resp = await self._client.post(f"{self._base_url}/api/generate", json=payload)
            resp.raise_for_status()
        except httpx.TimeoutException as exc:
            raise ProviderTimeoutError(f"Ollama timed out after {settings.llm_timeout_seconds}s") from exc
        except httpx.HTTPError as exc:
            raise ProviderError(f"Ollama request failed: {type(exc).__name__}") from exc

        data = resp.json()
        return CompletionResponse(
            text=data.get("response", ""),
            model=model,
            usage=Usage(
                prompt_tokens=data.get("prompt_eval_count", 0),
                completion_tokens=data.get("eval_count", 0),
            ),
            latency_ms=(time.perf_counter() - started) * 1000,
        )

    async def stream(self, req: CompletionRequest) -> AsyncIterator[str]:
        model = req.model or self._default_model
        payload = {
            "model": model,
            "prompt": req.prompt,
            "stream": True,
            "options": self._options(req),
        }
        try:
            async with self._client.stream(
                "POST", f"{self._base_url}/api/generate", json=payload, timeout=None
            ) as resp:
                resp.raise_for_status()
                async for line in resp.aiter_lines():
                    if not line.strip():
                        continue
                    try:
                        chunk = json.loads(line)
                    except json.JSONDecodeError:
                        continue
                    if token := chunk.get("response"):
                        yield token
                    if chunk.get("done"):
                        return
        except httpx.HTTPError as exc:
            raise ProviderError(f"Ollama stream failed: {type(exc).__name__}") from exc

    async def health(self) -> bool:
        try:
            resp = await self._client.get(f"{self._base_url}/api/tags", timeout=5.0)
            return resp.status_code == 200
        except httpx.HTTPError:
            return False

    async def list_models(self) -> list[str]:
        try:
            resp = await self._client.get(f"{self._base_url}/api/tags", timeout=5.0)
            resp.raise_for_status()
            return [m["name"] for m in resp.json().get("models", [])]
        except httpx.HTTPError:
            return []

    async def close(self) -> None:
        await self._client.aclose()
