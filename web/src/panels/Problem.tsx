import { ApiError } from "../api";

/** One panel's error, so a service that's down doesn't blank the whole page. */
export function Problem({ error, service }: { error: Error; service?: string }) {
  const down = error instanceof ApiError && (error.status === 0 || error.status >= 502);
  return (
    <p className="problem" role="alert">
      {down && service ? `${service} is not reachable` : error.message}
      {down && service && <span className="muted"> ({error.message})</span>}
    </p>
  );
}
