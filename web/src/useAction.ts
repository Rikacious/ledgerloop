import { useCallback, useState } from "react";

/**
 * One write at a time from a form: `run` marks it busy, keeps the error if it fails, and
 * returns the result (or undefined after a failure, which the form shows from `error`).
 */
export function useAction() {
  const [state, setState] = useState<{ busy: boolean; error: Error | null }>({
    busy: false,
    error: null,
  });
  const run = useCallback(async <T,>(fn: () => Promise<T>): Promise<T | undefined> => {
    setState({ busy: true, error: null });
    try {
      const result = await fn();
      setState({ busy: false, error: null });
      return result;
    } catch (e) {
      setState({ busy: false, error: e as Error });
      return undefined;
    }
  }, []);
  const clear = useCallback(() => setState({ busy: false, error: null }), []);
  return { ...state, run, clear };
}
