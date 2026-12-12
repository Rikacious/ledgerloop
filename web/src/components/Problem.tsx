import { ApiError } from "../api";

/** One panel's error, so a service that's down doesn't blank the whole page. */
export function Problem({ error, service }: { error: Error; service?: string }) {
  const down = error instanceof ApiError && (error.status === 0 || error.status >= 502);
  return (
    <div className="problem" role="alert">
      <strong>{down && service ? `${service} is not reachable` : "Something went wrong"}</strong>
      <span className="muted"> {error.message}</span>
    </div>
  );
}
