import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { App } from "./App";
import {
  AT_RISK_URL,
  EXCEPTIONS,
  INVOICE_21,
  QUEUE,
  QUEUE_URL,
  REVIEW_COUNT_URL,
  SUMMARY,
  SUMMARY_URL,
  stubApi,
} from "./test/fakeApi";

const at = (path: string) =>
  render(
    <MemoryRouter initialEntries={[path]}>
      <App />
    </MemoryRouter>,
  );

describe("overview", () => {
  it("shows the headline figures, money at risk by problem, and the match rates", async () => {
    stubApi({ [SUMMARY_URL]: { body: SUMMARY }, [REVIEW_COUNT_URL]: { body: QUEUE } });
    at("/");

    const atRisk = await screen.findByRole("link", { name: /Money at risk/ });
    expect(atRisk).toHaveTextContent("₹25,52,623.21");
    expect(atRisk).toHaveTextContent("in 3 open exceptions");
    expect(screen.getAllByText("99.52%").length).toBeGreaterThan(0);
    expect(screen.getAllByText("76.23%").length).toBeGreaterThan(0);
    expect(await screen.findByRole("link", { name: /Invoices to review/ })).toHaveTextContent("1");
    expect(screen.getByText(/run #7 · data up to 29 Dec 2026 · finished 12 Dec 2026, 10:54 IST/)).toBeInTheDocument();

    const table = screen.getByRole("table");
    expect(within(table).getByText("Sales and settlements")).toBeInTheDocument();
    expect(within(table).getByText("Supplier payments")).toBeInTheDocument();
    expect(within(table).queryByText("duplicate_payment")).not.toBeInTheDocument();
    // A problem links to its list, with the same statuses the total counts.
    expect(within(table).getByRole("link", { name: "Bill paid twice" })).toHaveAttribute(
      "href",
      "/exceptions?kind=duplicate_payment&status=open%2Cin_review",
    );
  });

  it("keeps the invoice figure when recon-engine is down", async () => {
    stubApi({ [SUMMARY_URL]: "network-error", [REVIEW_COUNT_URL]: { body: QUEUE } });
    at("/");

    expect(await screen.findByRole("alert")).toHaveTextContent("recon-engine is not reachable");
    expect(await screen.findByRole("link", { name: /Invoices to review/ })).toHaveTextContent("1");
  });

  it("explains how to get a first run when there is none", async () => {
    stubApi({
      [SUMMARY_URL]: { status: 404, body: { error: "no succeeded reconciliation run yet" } },
      [REVIEW_COUNT_URL]: { body: { items: [], next_after_id: null } },
    });
    at("/");

    expect(await screen.findByText("No reconciliation yet")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "go to Data" })).toHaveAttribute("href", "/data");
  });
});

describe("navigation", () => {
  it("marks the current page and has a not-found page", async () => {
    stubApi({ [QUEUE_URL]: { body: QUEUE } });
    at("/invoices");
    expect(screen.getByRole("link", { name: "Invoices" })).toHaveClass("active");
    expect(screen.getByRole("link", { name: "Overview" })).not.toHaveClass("active");
  });

  it("shows a not-found page for an unknown address", () => {
    stubApi({});
    at("/nope");
    expect(screen.getByText("Page not found")).toBeInTheDocument();
  });
});

describe("exceptions", () => {
  it("lists what is at risk by default and filters by problem from the address", async () => {
    const calls = stubApi({
      [AT_RISK_URL]: { body: EXCEPTIONS },
      "/api/recon/exceptions?kind=excess_fee&status=resolved&limit=25&after_id=0": {
        body: { run_id: 7, exceptions: [], next_after_id: null },
      },
    });
    at("/exceptions");

    expect(await screen.findByRole("button", { name: "Bill paid twice" })).toBeInTheDocument();
    expect(screen.getByText("ORD-0042")).toBeInTheDocument();
    expect(screen.getByText("Run #7")).toBeInTheDocument();

    await userEvent.selectOptions(screen.getByLabelText("Problem"), "excess_fee");
    await userEvent.selectOptions(screen.getByLabelText("Status"), "resolved");
    expect(await screen.findByText("No exceptions match these filters")).toBeInTheDocument();
    expect(calls.at(-1)).toBe(
      "/api/recon/exceptions?kind=excess_fee&status=resolved&limit=25&after_id=0",
    );
  });

  it("opens an exception with its references and history, and closes it", async () => {
    stubApi({
      [AT_RISK_URL]: { body: EXCEPTIONS },
      "/api/recon/exceptions/2/events": {
        body: {
          exception_key: "excess_fee:T9",
          events: [
            {
              id: 1,
              from_status: "open",
              to_status: "in_review",
              assignee: "asha",
              note: "asked the gateway",
              created_at: "2026-12-12T06:00:00Z",
            },
          ],
        },
      },
    });
    at("/exceptions");

    await userEvent.click(await screen.findByRole("button", { name: "Fee overcharge" }));
    const panel = screen.getByRole("dialog", { name: "Fee overcharge" });
    expect(within(panel).getByText("₹79.21")).toBeInTheDocument();
    expect(within(panel).getByText("fee 2.4% vs 1.9% contract")).toBeInTheDocument();
    expect(await within(panel).findByText("asked the gateway")).toBeInTheDocument();

    await userEvent.click(within(panel).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});

describe("invoices", () => {
  it("shows the supplier and why each invoice waits, without opening it", async () => {
    stubApi({ [QUEUE_URL]: { body: QUEUE } });
    at("/invoices");

    expect(await screen.findByRole("button", { name: "Sagar Textiles" })).toBeInTheDocument();
    expect(screen.getByText("Duplicate of an earlier bill")).toBeInTheDocument();
    expect(screen.getByText("+1 more")).toBeInTheDocument();
    expect(screen.getByText("duplicate of #16")).toBeInTheDocument();
    expect(screen.getByText("11 Nov 2026")).toBeInTheDocument();
  });

  it("switches status with the tabs", async () => {
    const calls = stubApi({
      [QUEUE_URL]: { body: QUEUE },
      "/api/extractor/invoices?limit=25&after_id=0": { body: QUEUE },
    });
    at("/invoices");
    await screen.findByRole("button", { name: "Sagar Textiles" });

    await userEvent.click(screen.getByRole("tab", { name: "All" }));
    expect(screen.getByRole("tab", { name: "All" })).toHaveAttribute("aria-selected", "true");
    // The last column now shows each invoice's status.
    expect(await within(screen.getByRole("table")).findByText("Needs review")).toBeInTheDocument();
    expect(calls.at(-1)).toBe("/api/extractor/invoices?limit=25&after_id=0");
  });

  it("opens an invoice: reasons, fields as read, lines and GST checks", async () => {
    stubApi({ [QUEUE_URL]: { body: QUEUE }, "/api/extractor/invoices/21": { body: INVOICE_21 } });
    at("/invoices");

    await userEvent.click(await screen.findByRole("button", { name: "Sagar Textiles" }));
    const panel = screen.getByRole("dialog", { name: "Sagar Textiles" });
    expect(await within(panel).findByText("same bill as invoice 16")).toBeInTheDocument();
    expect(within(panel).getByText(/same bill \(supplier, number and financial year\) as invoice #16/)).toBeInTheDocument();
    const cgst = within(panel).getByRole("rowheader", { name: "CGST" }).closest("tr")!;
    expect(cgst).toHaveTextContent("not printed");
    expect(cgst).toHaveTextContent("medium");
    expect(within(panel).getByText("Cotton yarn")).toBeInTheDocument();
    expect(within(panel).getByText("Grand total adds up").closest("li")).toHaveClass("fail");
    expect(within(panel).getByText("Tax heads match the supply").closest("li")).toHaveClass("pass");
  });
});

describe("signed in", () => {
  it("shows who the proxy signed in", async () => {
    stubApi({ "/api/me": { body: { user: "asha" } }, [QUEUE_URL]: { body: QUEUE } });
    at("/invoices");
    expect(await screen.findByText("asha")).toBeInTheDocument();
    expect(screen.getByText(/Signed in as/)).toBeInTheDocument();
  });
});

describe("invoice actions", () => {
  const extracted = { ...INVOICE_21, status: "extracted", reasons: [], duplicate_of: null };

  it("corrects a field, which confirms the flagged ones, then approves", async () => {
    const calls = stubApi({
      [QUEUE_URL]: { body: QUEUE },
      "/api/extractor/invoices/21": { body: INVOICE_21 },
      "PATCH /api/extractor/invoices/21": { body: extracted },
      "POST /api/extractor/invoices/21/approve": {
        body: {
          ...extracted,
          status: "approved",
          events: [
            ...INVOICE_21.events,
            { event: "corrected", actor: "asha", detail: {}, at: "2026-12-12T06:00:00Z" },
            { event: "approved", actor: "asha", detail: {}, at: "2026-12-12T06:01:00Z" },
          ],
        },
      },
    });
    at("/invoices");
    await userEvent.click(await screen.findByRole("button", { name: "Sagar Textiles" }));
    const panel = screen.getByRole("dialog", { name: "Sagar Textiles" });
    const approve = await within(panel).findByRole("button", { name: "Approve" });
    expect(approve).toBeDisabled(); // something is still in doubt

    await userEvent.click(within(panel).getByRole("button", { name: "Correct fields" }));
    const total = within(panel).getByLabelText("Grand total");
    await userEvent.clear(total);
    await userEvent.type(total, "17,04,716.00");
    await userEvent.click(within(panel).getByRole("button", { name: "Save and re-check" }));

    // The changed field, plus the two a reason points at, confirmed as shown.
    expect(calls.sent.at(-1)).toEqual({
      method: "PATCH",
      url: "/api/extractor/invoices/21",
      body: {
        fields: { invoice_no: "SG-2627-00022", cgst_total: null, grand_total: "17,04,716.00" },
      },
    });
    // No reviewer in any body: the proxy adds who is acting.
    await userEvent.click(await within(panel).findByRole("button", { name: "Approve" }));
    expect(calls.sent.at(-1)).toMatchObject({ method: "POST", body: {} });
    expect(await within(panel).findByText(/Approved\. It is queued for recon-engine/)).toBeInTheDocument();
    expect(within(panel).getAllByText("by asha")).toHaveLength(2);
    expect(within(panel).queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();

    // Closing a changed invoice reloads the queue.
    await userEvent.click(within(panel).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(calls.filter((c) => c === QUEUE_URL)).toHaveLength(2));
  });

  it("shows what still blocks an approval the service refuses", async () => {
    stubApi({
      [QUEUE_URL]: { body: QUEUE },
      "/api/extractor/invoices/21": { body: extracted },
      "POST /api/extractor/invoices/21/approve": {
        status: 409,
        body: {
          detail: {
            message: "invoice is needs_review; only an invoice with nothing in doubt can be approved.",
            reasons: [{ code: "rule_failed", field: "tax_heads", detail: "" }],
          },
        },
      },
    });
    at("/invoices");
    await userEvent.click(await screen.findByRole("button", { name: "Sagar Textiles" }));
    const panel = screen.getByRole("dialog");
    await userEvent.click(await within(panel).findByRole("button", { name: "Approve" }));

    expect(await within(panel).findByRole("alert")).toHaveTextContent("only an invoice with nothing in doubt");
    expect(within(panel).getByText("Wrong tax heads (CGST + SGST vs IGST)")).toBeInTheDocument();
  });

  it("rejects only with a reason", async () => {
    const calls = stubApi({
      [QUEUE_URL]: { body: QUEUE },
      "/api/extractor/invoices/21": { body: INVOICE_21 },
      "POST /api/extractor/invoices/21/reject": { body: { ...INVOICE_21, status: "rejected" } },
    });
    at("/invoices");
    await userEvent.click(await screen.findByRole("button", { name: "Sagar Textiles" }));
    const panel = screen.getByRole("dialog");
    await userEvent.click(await within(panel).findByRole("button", { name: "Reject" }));

    const confirm = within(panel).getByRole("button", { name: "Reject invoice" });
    expect(confirm).toBeDisabled();
    await userEvent.type(within(panel).getByLabelText("Why reject it?"), "a duplicate of #16");
    await userEvent.click(confirm);

    expect(calls.sent.at(-1)).toMatchObject({
      method: "POST",
      url: "/api/extractor/invoices/21/reject",
      body: { reason: "a duplicate of #16" },
    });
    expect(await within(panel).findByText("Rejected")).toBeInTheDocument();
  });
});

describe("exception actions", () => {
  it("changes status and adds a note; the history shows who", async () => {
    let saved = false;
    const calls = stubApi({
      [AT_RISK_URL]: { body: EXCEPTIONS },
      "/api/recon/exceptions/2/events": () => ({
        body: {
          exception_key: "excess_fee:T9",
          events: saved
            ? [
                {
                  id: 9,
                  from_status: "in_review",
                  to_status: "resolved",
                  assignee: "asha",
                  note: "refund received",
                  actor: "ravi",
                  created_at: "2026-12-12T07:00:00Z",
                },
              ]
            : [],
        },
      }),
      "PATCH /api/recon/exceptions/2": (req) => {
        saved = true;
        return { body: { ...EXCEPTIONS.exceptions[1], ...(req.body as object) } };
      },
    });
    at("/exceptions");
    await userEvent.click(await screen.findByRole("button", { name: "Fee overcharge" }));
    const panel = screen.getByRole("dialog");
    const save = within(panel).getByRole("button", { name: "Save" });
    expect(save).toBeDisabled(); // nothing changed yet

    await userEvent.selectOptions(within(panel).getByLabelText("Status"), "resolved");
    await userEvent.type(within(panel).getByLabelText("Note"), "refund received");
    await userEvent.click(save);

    await waitFor(() => expect(calls.sent.some((r) => r.method === "PATCH")).toBe(true));
    expect(calls.sent.find((r) => r.method === "PATCH")).toEqual({
      method: "PATCH",
      url: "/api/recon/exceptions/2",
      body: { status: "resolved", note: "refund received" },
    });
    expect(await within(panel).findByText(/ravi ·/)).toBeInTheDocument();
    expect(within(panel).getByLabelText("Note")).toHaveValue("");

    await userEvent.click(within(panel).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(calls.filter((c) => c === AT_RISK_URL)).toHaveLength(2));
  });
});
