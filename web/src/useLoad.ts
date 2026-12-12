import { useCallback, useEffect, useEffectEvent, useState } from "react";

export type Load<T> =
  | { state: "loading" }
  | { state: "error"; error: Error }
  | { state: "ok"; data: T };

/**
 * Runs `fn` whenever `key` changes and whenever `reload` is called; a request that a newer
 * one overtakes is aborted. `key` names what is loaded (for example `invoice:42`), so the
 * effect's only dependency is a string the linter can check, and `fn` may close over
 * anything. "Loading" is derived during render: the hook never sets state synchronously
 * inside the effect, only when a request settles.
 */
export function useLoad<T>(fn: (signal: AbortSignal) => Promise<T>, key: string) {
  const [tick, setTick] = useState(0);
  const request = `${key}#${tick}`;
  const [settled, setSettled] = useState<{ request: string; load: Load<T> } | null>(null);
  const run = useEffectEvent(fn);

  useEffect(() => {
    const ctrl = new AbortController();
    run(ctrl.signal).then(
      (data) => setSettled({ request, load: { state: "ok", data } }),
      (error: Error) => {
        if (error.name !== "AbortError") setSettled({ request, load: { state: "error", error } });
      },
    );
    return () => ctrl.abort();
  }, [request]);

  const reload = useCallback(() => setTick((t) => t + 1), []);
  const load: Load<T> = settled?.request === request ? settled.load : { state: "loading" };
  return [load, reload] as const;
}
