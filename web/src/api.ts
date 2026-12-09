// Typed reads of the two services, through the same-origin proxy (vite.config.ts in dev,
// nginx.conf in the container). The dashboard only reads: approving and resolving stay in
// the APIs, so there is no write path here to secure.

export const RECON = "/api/recon";
export const EXTRACTOR = "/api/extractor";

export interface Matched {
  matched: number;
  eligible: number;
}

export interface KindTotal {
  count: number;
  delta_paise: number;
}

export interface Summary {
  run: { id: number; as_of: string; finished_at: string | null; exceptions_total: number };
  match_rate: { orders: Matched; batches: Matched; payables: Matched };
  exceptions: { kind: string; status: string; count: number; delta_paise: number }[];
  at_risk: KindTotal & { by_kind: Record<string, KindTotal> };
}

export interface QueueItem {
  id: number;
  status: string;
  file_name: string;
  supplier_gstin: string | null;
  invoice_no_norm: string | null;
  invoice_date: string | null;
  grand_total_paise: number | null;
  duplicate_of: number | null;
  reason_count: number;
}

export interface QueuePage {
  items: QueueItem[];
  next_after_id: number | null;
}

export interface Reason {
  code: string;
  field: string | null;
  detail: string;
}

export interface InvoiceDetail {
  id: number;
  reasons: Reason[];
}

/** An HTTP failure, with the service's own message when it sent one. */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
  }
}

export async function getJson<T>(url: string, signal?: AbortSignal): Promise<T> {
  let res: Response;
  try {
    res = await fetch(url, { signal, headers: { Accept: "application/json" } });
  } catch (e) {
    if (e instanceof DOMException && e.name === "AbortError") throw e;
    throw new ApiError(0, "service unreachable");
  }
  if (!res.ok) {
    let message = `${res.status} ${res.statusText}`;
    try {
      const body = await res.json();
      // recon-engine sends {error}; FastAPI sends {detail}.
      const detail = body?.error ?? body?.detail;
      if (typeof detail === "string") message = detail;
      else if (typeof detail?.message === "string") message = detail.message;
    } catch {
      // A proxy error page (502 when a service is down) isn't JSON; keep the status line.
    }
    throw new ApiError(res.status, message);
  }
  return (await res.json()) as T;
}

export const fetchSummary = (signal?: AbortSignal) => getJson<Summary>(`${RECON}/summary`, signal);

export const fetchQueue = (afterId: number, signal?: AbortSignal) =>
  getJson<QueuePage>(
    `${EXTRACTOR}/invoices?status=needs_review&limit=20&after_id=${afterId}`,
    signal,
  );

export const fetchInvoice = (id: number, signal?: AbortSignal) =>
  getJson<InvoiceDetail>(`${EXTRACTOR}/invoices/${id}`, signal);
