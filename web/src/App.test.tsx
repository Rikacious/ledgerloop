import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "./App";
import { QUEUE, QUEUE_URL, SUMMARY, SUMMARY_URL, stubApi } from "./test/fakeApi";

describe("App", () => {
  it("shows the run, the match rates, the exceptions at risk and the review queue", async () => {
    stubApi({ [SUMMARY_URL]: { body: SUMMARY }, [QUEUE_URL]: { body: QUEUE } });
    render(<App />);

    expect(await screen.findByText("99.52%")).toBeInTheDocument();
    expect(screen.getByText(/₹25,52,623.21 at risk in 3 open exceptions/)).toBeInTheDocument();
    expect(screen.getByText("76.23%")).toBeInTheDocument();
    expect(await screen.findByText("SG-2627-00022")).toBeInTheDocument();
    expect(screen.getByText("dup #16")).toBeInTheDocument();
  });

  it("uses plain-English names and dates", async () => {
    stubApi({ [SUMMARY_URL]: { body: SUMMARY }, [QUEUE_URL]: { body: QUEUE } });
    render(<App />);

    expect(await screen.findByText("Bill paid twice")).toHaveAttribute(
      "title",
      expect.stringContaining("second bank payment"),
    );
    expect(screen.getByText("Fee overcharge")).toBeInTheDocument();
    expect(screen.queryByText("duplicate_payment")).not.toBeInTheDocument();
    expect(screen.getByText("29 Dec 2026")).toBeInTheDocument();
    expect(screen.getByText(/finished 12 Dec 2026, 10:54 IST/)).toBeInTheDocument();
    expect(await screen.findByText("11 Nov 2026")).toBeInTheDocument();
  });

  it("totals only open and in-review exceptions until 'all statuses' is chosen", async () => {
    stubApi({ [SUMMARY_URL]: { body: SUMMARY }, [QUEUE_URL]: { body: QUEUE } });
    render(<App />);
    const table = (await screen.findByText("Exceptions by kind")).closest("section")!;
    const total = () => within(table).getByText("Total").closest("tr")!;

    expect(total()).toHaveTextContent("₹25,52,623.21");
    await userEvent.selectOptions(within(table).getByRole("combobox"), "all");
    expect(total()).toHaveTextContent("₹25,52,723.21");
  });

  it("keeps the review queue working when recon-engine is down", async () => {
    stubApi({ [SUMMARY_URL]: "network-error", [QUEUE_URL]: { body: QUEUE } });
    render(<App />);

    expect(await screen.findByRole("alert")).toHaveTextContent("recon-engine is not reachable");
    expect(await screen.findByText("SG-2627-00022")).toBeInTheDocument();
  });

  it("explains how to get a first run when there is none", async () => {
    stubApi({
      [SUMMARY_URL]: { status: 404, body: { error: "no reconciliation run yet" } },
      [QUEUE_URL]: { body: { items: [], next_after_id: null } },
    });
    render(<App />);

    expect(await screen.findByText(/No reconciliation run yet/)).toBeInTheDocument();
    expect(screen.getByText("No invoice is waiting for review.")).toBeInTheDocument();
  });

  it("loads an invoice's reasons when its row is opened", async () => {
    const calls = stubApi({
      [SUMMARY_URL]: { body: SUMMARY },
      [QUEUE_URL]: { body: QUEUE },
      "/api/extractor/invoices/21": {
        body: {
          id: 21,
          reasons: [
            { code: "duplicate_invoice", field: "invoice_no", detail: "same bill as invoice 16" },
          ],
        },
      },
    });
    render(<App />);

    await userEvent.click(await screen.findByText("SG-2627-00022"));
    expect(await screen.findByText("Duplicate of an earlier bill")).toBeInTheDocument();
    expect(screen.getByText(/same bill as invoice 16/)).toBeInTheDocument();
    expect(calls).toContain("/api/extractor/invoices/21");
  });
});
