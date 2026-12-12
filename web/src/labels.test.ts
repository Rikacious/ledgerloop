import { describe, expect, it } from "vitest";
import { EXCEPTION_KINDS, fieldLabel, kindInfo, reasonLabel, reasonTone } from "./labels";

// Every kind recon-engine can raise (ExceptionKind::ALL in recon/model.rs).
const RECON_KINDS = [
  "missing_settlement",
  "partial_payment",
  "excess_fee",
  "delayed_settlement",
  "duplicate_refund",
  "batch_mismatch",
  "orphan_bank_credit",
  "unknown_settlement_line",
  "missing_payout",
  "overdue_payable",
  "payment_mismatch",
  "duplicate_payment",
  "unexplained_debit",
];

describe("exception kinds", () => {
  it("names every kind recon-engine raises, and only those", () => {
    expect(Object.keys(EXCEPTION_KINDS).sort()).toEqual([...RECON_KINDS].sort());
  });

  it("gives each a label and a description", () => {
    for (const k of RECON_KINDS) {
      expect(kindInfo(k).label).not.toBe(k);
      expect(kindInfo(k).description).not.toBe("");
    }
  });

  it("shows an unknown kind as its code", () => {
    expect(kindInfo("brand_new_kind").label).toBe("brand_new_kind");
  });
});

describe("review reasons", () => {
  it.each([
    ["rule_failed", "tax_heads", "Wrong tax heads (CGST + SGST vs IGST)"],
    ["rule_failed", "some_new_rule", "Rule failed: some_new_rule"],
    ["duplicate_invoice", "invoice_no", "Duplicate of an earlier bill"],
    ["low_confidence", "cgst_total", "Unsure reading"],
    ["llm_refused", null, "The model declined to read it"],
    ["something_else", null, "something_else"],
  ])("%s / %s -> %s", (code, field, want) => {
    expect(reasonLabel(code, field)).toBe(want);
  });

  it("marks problems with the bill apart from doubts about the reading", () => {
    expect(reasonTone("rule_failed")).toBe("problem");
    expect(reasonTone("duplicate_invoice")).toBe("problem");
    expect(reasonTone("low_confidence")).toBe("check");
  });

  it.each([
    ["invoice_no", "Invoice number"],
    ["cgst_total", "CGST"],
    ["some_field", "some field"],
    ["lines[0]", "Line 1"],
    ["lines[2].tax_rate", "Line 3 tax rate"],
  ])("field %s -> %s", (field, want) => {
    expect(fieldLabel(field)).toBe(want);
  });
});
