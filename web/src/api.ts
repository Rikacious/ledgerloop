// Typed calls to the two services, through the same-origin proxy (vite.config.ts in dev,
// nginx.conf in the container). The proxy signs the user in and adds `X-Reviewer`, so no
// request here names who is acting: the services take it from that header (decision 42).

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

export interface ReasonRef {
  code: string;
  field: string | null;
}

export interface QueueItem {
  id: number;
  status: string;
  file_name: string;
  supplier_gstin: string | null;
  supplier_name: string | null;
  invoice_no_norm: string | null;
  invoice_date: string | null;
  grand_total_paise: number | null;
  duplicate_of: number | null;
  /** Problems with the bill first (a failed rule, a duplicate), then doubts about the reading. */
  reasons: ReasonRef[];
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

/** One header value as the model read it (after normalisation, or as a reviewer corrected it). */
export interface ReadValue {
  value: string | null;
  confidence: "high" | "medium" | "low";
  evidence: string | null;
}

export interface LineRead {
  description: string;
  hsn: string | null;
  qty: string | null;
  unit_price: string | null;
  taxable: string;
  rate: string;
  cgst: string | null;
  sgst: string | null;
  igst: string | null;
  confidence: "high" | "medium" | "low";
}

export type Fields = Record<string, ReadValue | LineRead[]> & { lines?: LineRead[] };

export interface RuleResult {
  rule: string;
  passed: boolean;
  detail: string;
  delta_paise: number | null;
}

export interface InvoiceDetail {
  id: number;
  status: string;
  file_name: string;
  media_type: string;
  fields: Fields | null;
  reasons: Reason[];
  rules: RuleResult[] | null;
  bill: {
    supplier_gstin: string | null;
    financial_year: string | null;
    invoice_no: string | null;
    invoice_date: string | null;
    grand_total_paise: number | null;
  };
  duplicate_of: number | null;
  /** Oldest first: uploaded, corrected, approved, rejected, sent, … and who did it. */
  events: { event: string; actor: string; detail: Record<string, unknown>; at: string }[];
  extraction: {
    model: string | null;
    latency_ms: number | null;
    cost_inr_paise: number | null;
    cache_hit: boolean | null;
  } | null;
  created_at: string;
}

export interface ExceptionRow {
  id: number;
  kind: string;
  severity: "low" | "medium" | "high";
  delta_paise: number;
  exception_key: string;
  order_ref: string | null;
  payment_id: string | null;
  txn_id: string | null;
  settlement_id: string | null;
  bank_transaction_id: number | null;
  bank_ref: string | null;
  bank_date: string | null;
  payable_id: number | null;
  business_date: string | null;
  detail: string;
  status: string;
  assignee: string | null;
}

export interface ExceptionPage {
  run_id: number;
  exceptions: ExceptionRow[];
  next_after_id: number | null;
}

export interface ExceptionEvent {
  id: number;
  from_status: string;
  to_status: string;
  assignee: string | null;
  note: string | null;
  actor: string | null;
  created_at: string;
}

export interface History {
  exception_key: string;
  events: ExceptionEvent[];
}

/** An HTTP failure, with the service's own message when it sent one, and its JSON body. */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
    readonly body?: unknown,
  ) {
    super(message);
  }
}

async function request<T>(url: string, init: RequestInit): Promise<T> {
  let res: Response;
  try {
    res = await fetch(url, init);
  } catch (e) {
    if (e instanceof DOMException && e.name === "AbortError") throw e;
    throw new ApiError(0, "service unreachable");
  }
  if (!res.ok) {
    let message = `${res.status} ${res.statusText}`;
    let body: unknown;
    try {
      body = await res.json();
      // recon-engine sends {error}; FastAPI sends {detail}.
      const b = body as { error?: unknown; detail?: unknown } | null;
      const detail = (b?.error ?? b?.detail) as string | { message?: unknown } | undefined;
      if (typeof detail === "string") message = detail;
      else if (typeof detail?.message === "string") message = detail.message;
      // FastAPI's 422: a list of {msg} per invalid field.
      else if (Array.isArray(detail) && typeof detail[0]?.msg === "string") message = detail[0].msg;
    } catch {
      // A proxy error page (502 when a service is down) isn't JSON; keep the status line.
    }
    throw new ApiError(res.status, message, body);
  }
  return (await res.json()) as T;
}

export const getJson = <T>(url: string, signal?: AbortSignal) =>
  request<T>(url, { signal, headers: { Accept: "application/json" } });

const sendJson = <T>(method: "POST" | "PATCH", url: string, body: unknown) =>
  request<T>(url, {
    method,
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });

/** Who the proxy signed in: nginx answers /api/me in the container, Vite in development. */
export const fetchMe = (signal?: AbortSignal) => getJson<{ user: string }>("/api/me", signal);

export const approveInvoice = (id: number) =>
  sendJson<InvoiceDetail>("POST", `${EXTRACTOR}/invoices/${id}/approve`, {});

export const rejectInvoice = (id: number, reason: string) =>
  sendJson<InvoiceDetail>("POST", `${EXTRACTOR}/invoices/${id}/reject`, { reason });

/** Header field -> value (null: not printed). Sending a field's current value confirms it. */
export const correctInvoice = (id: number, fields: Record<string, string | null>) =>
  sendJson<InvoiceDetail>("PATCH", `${EXTRACTOR}/invoices/${id}`, { fields });

export interface ExceptionChange {
  status?: string;
  assignee?: string;
  note?: string;
}

export const changeException = (id: number, change: ExceptionChange) =>
  sendJson<ExceptionRow>("PATCH", `${RECON}/exceptions/${id}`, change);

export const fetchSummary = (signal?: AbortSignal) => getJson<Summary>(`${RECON}/summary`, signal);

/** A query string from the parameters that are set, in a fixed order (tests match on it). */
export function query(params: Record<string, string | number | null | undefined>): string {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v !== null && v !== undefined && v !== "") q.set(k, String(v));
  }
  const s = q.toString();
  return s ? `?${s}` : "";
}

export const PAGE = 25;

/** `status` "" lists every status. */
export const fetchInvoices = (
  status: string,
  afterId: number,
  signal?: AbortSignal,
  limit: number = PAGE,
) =>
  getJson<QueuePage>(
    `${EXTRACTOR}/invoices${query({ status, limit, after_id: afterId })}`,
    signal,
  );

/** `kind` "" is every kind; `status` is one status or several, comma-separated. */
export const fetchExceptions = (
  filter: { kind: string; status: string },
  afterId: number,
  signal?: AbortSignal,
) =>
  getJson<ExceptionPage>(
    `${RECON}/exceptions${query({ kind: filter.kind, status: filter.status, limit: PAGE, after_id: afterId })}`,
    signal,
  );

export const fetchHistory = (id: number, signal?: AbortSignal) =>
  getJson<History>(`${RECON}/exceptions/${id}/events`, signal);

export const fetchInvoice = (id: number, signal?: AbortSignal) =>
  getJson<InvoiceDetail>(`${EXTRACTOR}/invoices/${id}`, signal);
