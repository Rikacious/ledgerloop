import { useCallback, useEffect, useState } from "react";

export type Load<T> =
  | { state: "loading" }
  | { state: "error"; error: Error }
  | { state: "ok"; data: T };

/** Runs `fn` on mount and whenever `reload` is called; aborts a request that's overtaken. */
export function useLoad<T>(fn: (signal: AbortSignal) => Promise<T>, deps: unknown[]) {
  const [load, setLoad] = useState<Load<T>>({ state: "loading" });
  const [tick, setTick] = useState(0);
  useEffect(() => {
    const ctrl = new AbortController();
    setLoad({ state: "loading" });
    fn(ctrl.signal).then(
      (data) => setLoad({ state: "ok", data }),
      (error: Error) => {
        if (error.name !== "AbortError") setLoad({ state: "error", error });
      },
    );
    return () => ctrl.abort();
  }, [tick, ...deps]);
  const reload = useCallback(() => setTick((t) => t + 1), []);
  return [load, reload] as const;
}
