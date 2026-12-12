import { useEffect, useEffectEvent, useState } from "react";
import type { Load } from "./useLoad";

/**
 * Calls `fn` every `everyMs` until `done(data)` is true, then calls `onDone(data)` once.
 * `key` names what is watched (for example `job:12`); null watches nothing. Unlike useLoad,
 * the last answer stays on screen between polls, so the status doesn't flash "loading"
 * every second. A failed poll stops the loop and shows the error.
 *
 * Polling, not a server push: a reconciliation takes seconds, and polling needs no new
 * connection type through the proxy (decision 43).
 */
export function usePoll<T>(
  fn: (signal: AbortSignal) => Promise<T>,
  key: string | null,
  done: (data: T) => boolean,
  onDone?: (data: T) => void,
  everyMs = 1000,
): Load<T> | null {
  const [settled, setSettled] = useState<{ key: string; load: Load<T> } | null>(null);
  const run = useEffectEvent(fn);
  const isDone = useEffectEvent(done);
  const finished = useEffectEvent((data: T) => onDone?.(data));

  useEffect(() => {
    if (key === null) return;
    const ctrl = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tick = async () => {
      try {
        const data = await run(ctrl.signal);
        setSettled({ key, load: { state: "ok", data } });
        if (isDone(data)) finished(data);
        else timer = setTimeout(tick, everyMs);
      } catch (e) {
        const error = e as Error;
        if (error.name !== "AbortError") setSettled({ key, load: { state: "error", error } });
      }
    };
    void tick();
    return () => {
      ctrl.abort();
      clearTimeout(timer);
    };
  }, [key, everyMs]);

  if (key === null) return null;
  return settled?.key === key ? settled.load : { state: "loading" };
}
