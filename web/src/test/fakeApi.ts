// A fake of the two services' HTTP APIs for component tests: `fetch` is replaced by a
// function that answers from a table of path -> response. An unknown path fails the test.
import { vi } from "vitest";
import type { ExceptionPage, ExceptionRow, InvoiceDetail, QueuePage, Summary } from "../api";

export type Route = { status?: number; body?: unknown } | "network-error";

export interface SentRequest {
  method: string;
  url: string;
  body: unknown;
}

/** A JSON body parsed; a multipart form as {field: value}, with a file as its name. */
function parseBody(body: BodyInit | null | undefined): unknown {
  if (!body) return undefined;
  if (body instanceof FormData) {
    return Object.fromEntries(
      [...body.entries()].map(([k, v]) => [k, typeof v === "string" ? v : `file:${v.name}`]),
    );
  }
  return JSON.parse(String(body));
}

/**
 * Routes are keyed by URL for a GET and by "METHOD URL" otherwise. A route may be a function
 * of the request, for an answer that changes after a write. Returns the URLs requested, in
 * order, with every request (method, URL, parsed body) on `.sent`.
 */
export function stubApi(routes: Record<string, Route | ((req: SentRequest) => Route)>) {
  const sent: SentRequest[] = [];
  const calls = Object.assign([] as string[], { sent });
  const fetchMock = vi.fn<(input: RequestInfo | URL, init?: RequestInit) => Promise<Response>>(
    async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      const req = { method, url, body: parseBody(init?.body) };
      calls.push(url);
      sent.push(req);
      const found = routes[method === "GET" ? url : `${method} ${url}`];
      if (found === undefined) throw new Error(`unexpected request: ${method} ${url}`);
      const route = typeof found === "function" ? found(req) : found;
      if (route === "network-error") throw new TypeError("Failed to fetch");
      return new Response(JSON.stringify(route.body ?? {}), {
        status: route.status ?? 200,
        headers: { "Content-Type": "application/json" },
      });
    },
  );
  vi.stubGlobal("fetch", fetchMock);
  return calls;
}

export const SUMMARY: Summary = {
  run: { id: 7, as_of: "2026-12-29", finished_at: "2026-12-12T05:24:24Z", exceptions_total: 3 },
  match_rate: {
    orders: { matched: 4976, eligible: 5000 },
    batches: { matched: 35, eligible: 35 },
    payables: { matched: 93, eligible: 122 },
  },
  exceptions: [
    { kind: "duplicate_payment", status: "open", count: 2, delta_paise: 2_552_544_00 },
    { kind: "excess_fee", status: "open", count: 1, delta_paise: 79_21 },
    { kind: "excess_fee", status: "resolved", count: 4, delta_paise: 100_00 },
  ],
  at_risk: {
    count: 3,
    delta_paise: 2_552_623_21,
    by_kind: {
      duplicate_payment: { count: 2, delta_paise: 2_552_544_00 },
      excess_fee: { count: 1, delta_paise: 79_21 },
    },
  },
};

export const QUEUE: QueuePage = {
  items: [
    {
      id: 21,
      status: "needs_review",
      file_name: "invoice_021.pdf",
      supplier_gstin: "24DSJCR2199U1Z9",
      supplier_name: "Sagar Textiles",
      invoice_no_norm: "SG-2627-00022",
      invoice_date: "2026-11-11",
      grand_total_paise: 17_04_715_00,
      duplicate_of: 16,
      reasons: [
        { code: "duplicate_invoice", field: "invoice_no" },
        { code: "low_confidence", field: "cgst_total" },
      ],
      reason_count: 2,
    },
  ],
  next_after_id: null,
};

const read = (value: string | null, confidence: "high" | "medium" | "low" = "high") => ({
  value,
  confidence,
  evidence: value,
});

export const INVOICE_21: InvoiceDetail = {
  id: 21,
  status: "needs_review",
  file_name: "invoice_021.pdf",
  media_type: "application/pdf",
  fields: {
    supplier_name: read("Sagar Textiles"),
    supplier_gstin: read("24DSJCR2199U1Z9"),
    invoice_no: read("SG-2627-00022"),
    invoice_date: read("2026-11-11"),
    cgst_total: read(null, "medium"),
    igst_total: read("2,60,040.00"),
    grand_total: read("17,04,715.00"),
    lines: [
      {
        description: "Cotton yarn",
        hsn: "5205",
        qty: "100",
        unit_price: "14,446.75",
        taxable: "14,44,675.00",
        rate: "18%",
        cgst: null,
        sgst: null,
        igst: "2,60,040.00",
        confidence: "high",
      },
    ],
  },
  reasons: [
    { code: "duplicate_invoice", field: "invoice_no", detail: "same bill as invoice 16" },
    { code: "low_confidence", field: "cgst_total", detail: "medium" },
  ],
  rules: [
    { rule: "tax_heads", passed: true, detail: "", delta_paise: null },
    { rule: "grand_total", passed: false, detail: "off by ₹1.00", delta_paise: 100 },
  ],
  bill: {
    supplier_gstin: "24DSJCR2199U1Z9",
    financial_year: "2026-27",
    invoice_no: "SG-2627-00022",
    invoice_date: "2026-11-11",
    grand_total_paise: 17_04_715_00,
  },
  duplicate_of: 16,
  events: [{ event: "uploaded", actor: "", detail: {}, at: "2026-12-12T05:00:00Z" }],
  extraction: { model: "fake", latency_ms: 1200, cost_inr_paise: 0, cache_hit: false },
  created_at: "2026-12-12T05:00:00Z",
};

const exception = (over: Partial<ExceptionRow>): ExceptionRow => ({
  id: 1,
  kind: "duplicate_payment",
  severity: "high",
  delta_paise: 1_276_272_00,
  exception_key: "duplicate_payment:abc",
  order_ref: null,
  payment_id: null,
  txn_id: null,
  settlement_id: null,
  bank_transaction_id: 9,
  bank_ref: "UTR123",
  bank_date: "2026-12-03",
  payable_id: 44,
  business_date: "2026-12-03",
  detail: "bill 44 is already paid by bank row 8",
  status: "open",
  assignee: null,
  ...over,
});

export const EXCEPTIONS: ExceptionPage = {
  run_id: 7,
  exceptions: [
    exception({ id: 1 }),
    exception({
      id: 2,
      kind: "excess_fee",
      severity: "low",
      delta_paise: 79_21,
      exception_key: "excess_fee:T9",
      order_ref: "ORD-0042",
      bank_ref: null,
      payable_id: null,
      status: "in_review",
      assignee: "asha",
      detail: "fee 2.4% vs 1.9% contract",
    }),
  ],
  next_after_id: null,
};

export const SUMMARY_URL = "/api/recon/summary";
export const REVIEW_COUNT_URL =
  "/api/extractor/invoices?status=needs_review&limit=200&after_id=0";
export const QUEUE_URL = "/api/extractor/invoices?status=needs_review&limit=25&after_id=0";
export const AT_RISK_URL = "/api/recon/exceptions?status=open%2Cin_review&limit=25&after_id=0";

export const IMPORTS_URL = "/api/recon/imports?limit=10";
export const RUNS_URL = "/api/recon/recon-runs?limit=10";
