// Loading data from the dashboard: statement imports, reconciliation jobs, invoice uploads.
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { ImportSummary, Job, RunBrief } from "./api";
import { IMPORTS_URL, INVOICE_21, QUEUE, QUEUE_URL, RUNS_URL, stubApi } from "./test/fakeApi";

const at = (path: string) =>
  render(
    <MemoryRouter initialEntries={[path]}>
      <App />
    </MemoryRouter>,
  );

const csv = (name: string) => new File(["order_id,amount\n"], name, { type: "text/csv" });

const IMPORTED: ImportSummary = {
  id: 4,
  kind: "bank",
  file_name: "bank.csv",
  account_ref: "ACC-0001",
  rows_total: 40,
  rows_inserted: 38,
  rows_duplicate: 0,
  rows_rejected: 2,
  elapsed_ms: 12,
  created_at: "2026-12-12T06:00:00Z",
  duplicate_file: false,
  errors: [
    { line_no: 7, raw_line: "x", reason: "amount is not a number" },
    { line_no: 19, raw_line: "y", reason: "missing value date" },
  ],
  errors_truncated: false,
};

const RUN: RunBrief = {
  id: 3,
  job_id: 5,
  status: "succeeded",
  as_of: "2026-12-29",
  started_at: "2026-12-12T06:00:00Z",
  finished_at: "2026-12-12T06:00:02Z",
  elapsed_ms: 2000,
  error: null,
  orders_matched: 4976,
  orders_unmatched: 24,
  batches_matched: 35,
  batches_unmatched: 0,
  payables_matched: 93,
  payables_unmatched: 29,
  exceptions_total: 61,
};

const job = (status: Job["status"], over: Partial<Job> = {}): Job => ({
  id: 5,
  status,
  attempts: status === "queued" ? 0 : 1,
  max_attempts: 3,
  last_error: null,
  result: status === "succeeded" ? { run_id: 3 } : null,
  created_at: "2026-12-12T06:00:00Z",
  updated_at: "2026-12-12T06:00:01Z",
  ...over,
});

const empty = { items: [], next_before_id: null };

afterEach(() => {
  vi.useRealTimers();
});

describe("importing a file", () => {
  it("needs an account for a bank statement, sends the form, and shows what was stored", async () => {
    let imported = false;
    const calls = stubApi({
      [IMPORTS_URL]: () => ({ body: imported ? { items: [IMPORTED], next_before_id: null } : empty }),
      [RUNS_URL]: { body: empty },
      "POST /api/recon/imports": () => {
        imported = true;
        return { status: 201, body: IMPORTED };
      },
    });
    at("/data");
    expect(await screen.findByText("Nothing imported yet")).toBeInTheDocument();

    await userEvent.selectOptions(screen.getByLabelText("What it is"), "bank");
    await userEvent.upload(screen.getByLabelText(/Choose a CSV file/), csv("bank.csv"));
    const submit = screen.getByRole("button", { name: "Import" });
    expect(submit).toBeDisabled(); // no account yet

    await userEvent.type(screen.getByLabelText("Bank account"), "ACC-0001");
    await userEvent.click(submit);

    expect(calls.sent.find((r) => r.method === "POST")).toEqual({
      method: "POST",
      url: "/api/recon/imports",
      body: { kind: "bank", account_ref: "ACC-0001", file: "file:bank.csv" },
    });
    expect(await screen.findByText(/imported as #4: 38 new rows, 2 rejected/)).toBeInTheDocument();
    expect(screen.getByText("missing value date")).toBeInTheDocument();
    // The recent-imports list reloads with the new file.
    const recent = (await screen.findByRole("heading", { name: "Recent imports" })).closest("section")!;
    expect(await within(recent).findByText("ACC-0001")).toBeInTheDocument();
  });

  it("says when the same file was imported before", async () => {
    stubApi({
      [IMPORTS_URL]: { body: empty },
      [RUNS_URL]: { body: empty },
      "POST /api/recon/imports": {
        body: { ...IMPORTED, kind: "orders", file_name: "orders.csv", duplicate_file: true, errors: [] },
      },
    });
    at("/data");
    await userEvent.upload(await screen.findByLabelText(/Choose a CSV file/), csv("orders.csv"));
    await userEvent.click(screen.getByRole("button", { name: "Import" }));
    expect(await screen.findByText(/was imported before \(import #4\)/)).toBeInTheDocument();
  });

  it("shows the service's reason when it refuses the file", async () => {
    stubApi({
      [IMPORTS_URL]: { body: empty },
      [RUNS_URL]: { body: empty },
      "POST /api/recon/imports": {
        status: 422,
        body: { error: "the header doesn't match an orders file" },
      },
    });
    at("/data");
    await userEvent.upload(await screen.findByLabelText(/Choose a CSV file/), csv("bank.csv"));
    await userEvent.click(screen.getByRole("button", { name: "Import" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("the header doesn't match an orders file");
  });
});

describe("running a reconciliation", () => {
  it("starts a job and follows it until the run is ready", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const answers = [job("queued"), job("running"), job("succeeded")];
    let finished = false;
    const calls = stubApi({
      [IMPORTS_URL]: { body: empty },
      [RUNS_URL]: () => ({ body: finished ? { items: [RUN], next_before_id: null } : empty }),
      "POST /api/recon/reconciliations": { status: 202, body: { job_id: 5, status: "queued" } },
      "/api/recon/jobs/5": () => {
        const next = answers.shift()!;
        if (next.status === "succeeded") finished = true;
        return { body: next };
      },
    });
    at("/data");
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    await user.click(await screen.findByRole("button", { name: "Run reconciliation" }));

    expect(calls.sent.find((r) => r.method === "POST")?.body).toEqual({});
    expect(await screen.findByText("Waiting for a worker")).toBeInTheDocument();
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(await screen.findByText("attempt 1 of 3", { exact: false })).toBeInTheDocument();
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(await screen.findByText(/Run #3 is ready/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "See the overview" })).toHaveAttribute("href", "/");

    // Polling stops, and the recent-runs list shows the new run.
    await act(() => vi.advanceTimersByTimeAsync(3000));
    expect(calls.filter((c) => c === "/api/recon/jobs/5")).toHaveLength(3);
    const runs = screen.getByRole("heading", { name: "Recent runs" }).closest("section")!;
    expect(await within(runs).findByText("61")).toBeInTheDocument();
  });

  it("picks the job up again from the address, and shows why it failed", async () => {
    stubApi({
      [IMPORTS_URL]: { body: empty },
      [RUNS_URL]: { body: empty },
      "/api/recon/jobs/5": { body: job("failed", { attempts: 3, last_error: "worker lost its lease" }) },
    });
    at("/data?job=5");
    expect(await screen.findByText("Failed")).toBeInTheDocument();
    expect(screen.getByText("worker lost its lease")).toBeInTheDocument();
  });
});

describe("uploading invoices", () => {
  it("uploads each file in turn, says what became of it, and opens one", async () => {
    const pdf = (name: string) => new File(["%PDF-1.7"], name, { type: "application/pdf" });
    const calls = stubApi({
      [QUEUE_URL]: { body: QUEUE },
      "/api/extractor/invoices/21": { body: INVOICE_21 },
      "POST /api/extractor/invoices": (() => {
        const answers = [
          { status: 201, body: INVOICE_21 },
          { status: 200, body: { ...INVOICE_21, id: 16, status: "approved" } },
          { status: 415, body: { detail: "expected a PDF, JPEG or PNG file" } },
        ];
        return () => answers.shift()!;
      })(),
    });
    at("/invoices");
    await userEvent.click(await screen.findByRole("button", { name: "Upload invoices" }));
    const panel = screen.getByRole("dialog", { name: "Upload invoices" });
    await userEvent.upload(within(panel).getByLabelText(/Choose invoice files/), [
      pdf("a.pdf"),
      pdf("b.pdf"),
      pdf("notes.pdf"),
    ]);

    expect(await within(panel).findByText("Not a PDF, JPEG or PNG file")).toBeInTheDocument();
    const rows = within(panel).getAllByRole("listitem");
    expect(rows[0]).toHaveTextContent("Needs review");
    expect(rows[1]).toHaveTextContent("already uploaded");
    expect(calls.sent.filter((r) => r.method === "POST").map((r) => r.body)).toEqual([
      { file: "file:a.pdf" },
      { file: "file:b.pdf" },
      { file: "file:notes.pdf" },
    ]);

    await userEvent.click(within(rows[0]).getByRole("button", { name: "Open #21" }));
    const detail = screen.getByRole("dialog", { name: "Sagar Textiles" });
    expect(await within(detail).findByText("same bill as invoice 16")).toBeInTheDocument();

    // Closing it reloads the queue, which now holds the new invoice.
    await userEvent.click(within(detail).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(calls.filter((c) => c === QUEUE_URL)).toHaveLength(2));
  });
});
