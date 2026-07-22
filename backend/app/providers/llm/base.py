"""
LLM provider contract.

Agents depend on this Protocol, never on a concrete client. Swapping Ollama for
OpenAI is a config change, not a code change, and tests inject a FakeLLMProvider
instead of monkeypatching HTTP.
"""
from __future__ import annotations

from collections.abc import AsyncIterator
from dataclasses import dataclass
from typing import Protocol, runtime_checkable


@dataclass(frozen=True, slots=True)
class CompletionRequest:
    prompt: str
    model: str | None = None
    temperature: float = 0.05
    max_tokens: int = 2048
    stop: tuple[str, ...] = ()
    json_mode: bool = False       # ask the provider for strict JSON where supported


@dataclass(frozen=True, slots=True)
class Usage:
    prompt_tokens: int = 0
    completion_tokens: int = 0

    @property
    def total_tokens(self) -> int:
        return self.prompt_tokens + self.completion_tokens


@dataclass(frozen=True, slots=True)
class CompletionResponse:
    text: str
    model: str
    usage: Usage = Usage()
    latency_ms: float = 0.0
    cached: bool = False


@runtime_checkable
class LLMProvider(Protocol):
    """Every LLM backend implements exactly this."""

    name: str

    async def complete(self, req: CompletionRequest) -> CompletionResponse: ...

    def stream(self, req: CompletionRequest) -> AsyncIterator[str]: ...

    async def health(self) -> bool: ...

    async def close(self) -> None: ...
