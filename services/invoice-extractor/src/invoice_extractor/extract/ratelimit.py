"""An in-process limit on LLM calls: at most N at once, and at most M started per minute.

Both limits protect the API key's rate limits and the budget when many invoices arrive at
once. 429s that still happen are retried by the SDK. The limits are per process: with several
replicas, divide the account's limits between them (DOCUMENTATION §7.7).
"""

import asyncio
import time
from collections import deque
from collections.abc import Awaitable, Callable


class RateLimiter:
    def __init__(
        self,
        max_concurrency: int,
        requests_per_minute: int,
        *,
        clock: Callable[[], float] = time.monotonic,
        sleep: Callable[[float], Awaitable[None]] = asyncio.sleep,
    ) -> None:
        if max_concurrency < 1 or requests_per_minute < 1:
            raise ValueError("limits must be at least 1")
        self._slots = asyncio.Semaphore(max_concurrency)
        self._per_minute = requests_per_minute
        self._starts: deque[float] = deque()  # start times within the last 60 s
        self._lock = asyncio.Lock()
        self._clock = clock
        self._sleep = sleep
        self.waited_s = 0.0  # total time callers spent waiting for the per-minute limit

    async def __aenter__(self) -> "RateLimiter":
        await self._slots.acquire()
        try:
            async with self._lock:  # one waiter at a time, so starts stay in order
                while True:
                    now = self._clock()
                    while self._starts and now - self._starts[0] >= 60.0:
                        self._starts.popleft()
                    if len(self._starts) < self._per_minute:
                        self._starts.append(now)
                        break
                    wait = 60.0 - (now - self._starts[0])
                    self.waited_s += wait
                    await self._sleep(wait)
        except BaseException:
            self._slots.release()
            raise
        return self

    async def __aexit__(self, *exc) -> None:
        self._slots.release()
