// A fake of the two services' HTTP APIs for component tests: `fetch` is replaced by a
// function that answers from a table of path -> response. An unknown path fails the test.
import { vi } from "vitest";
import type { QueuePage, Summary } from "../api";

export type Route = { status?: number; body?: unknown } | "network-error";

export function stubApi(routes: Record<string, Route>) {
  const calls: string[] = [];
  const fetchMock = vi.fn<(input: RequestInfo | URL) => Promise<Response>>(async (input) => {
    const url = String(input);
    calls.push(url);
    const route = routes[url];
    if (route === undefined) throw new Error(`unexpected request: ${url}`);
    if (route === "network-error") throw new TypeError("Failed to fetch");
    return new Response(JSON.stringify(route.body ?? {}), {
      status: route.status ?? 200,
      headers: { "Content-Type": "application/json" },
    });
  });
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
      invoice_no_norm: "SG-2627-00022",
      invoice_date: "2026-11-11",
      grand_total_paise: 17_04_715_00,
      duplicate_of: 16,
      reason_count: 1,
    },
  ],
  next_after_id: null,
};

export const SUMMARY_URL = "/api/recon/summary";
export const QUEUE_URL = "/api/extractor/invoices?status=needs_review&limit=20&after_id=0";
