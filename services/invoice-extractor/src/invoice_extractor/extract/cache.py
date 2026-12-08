"""Extraction cache: the same file is never sent to the model twice.

Key: (file SHA-256, model, prompt version). A new prompt or model is a new key, so changing
either re-extracts instead of serving an answer to a different question. The service stores
the cache in Postgres (the `extractions` table); this in-memory one is for tests and the eval.
"""

from typing import Protocol

from invoice_extractor.extract.provider import ProviderResult

CacheKey = tuple[str, str, str]


class ExtractionCache(Protocol):
    async def get(self, key: CacheKey) -> ProviderResult | None: ...

    async def put(self, key: CacheKey, result: ProviderResult) -> None: ...


class MemoryCache:
    def __init__(self) -> None:
        self._items: dict[CacheKey, ProviderResult] = {}

    async def get(self, key: CacheKey) -> ProviderResult | None:
        return self._items.get(key)

    async def put(self, key: CacheKey, result: ProviderResult) -> None:
        self._items[key] = result


class NoCache:
    """For the eval's measured runs: every file is a real call."""

    async def get(self, key: CacheKey) -> ProviderResult | None:
        return None

    async def put(self, key: CacheKey, result: ProviderResult) -> None:
        return None
