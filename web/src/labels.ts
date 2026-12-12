// Plain-English names for the codes the two services return. The APIs keep their stable
// snake_case codes (they are keys in the database, the eval and the docs); only the
// dashboard translates them. An unknown code is shown as-is, so a new kind added to a
// service still appears before this table learns its name.

export type Area = "sales" | "payables";

export interface KindInfo {
  label: string;
  /** One line a finance user can act on: what happened, and what the ₹ figure means. */
  description: string;
  area: Area;
}

export const EXCEPTION_KINDS: Record<string, KindInfo> = {
  missing_settlement: {
    label: "Missing settlement",
    description: "A customer paid, but the gateway never settled the order. ₹ is the order amount.",
    area: "sales",
  },
  partial_payment: {
    label: "Short settlement",
    description: "The gateway settled less than the order amount. ₹ is the shortfall.",
    area: "sales",
  },
  excess_fee: {
    label: "Fee overcharge",
    description: "The gateway charged more fee and GST than the contract allows. ₹ is the excess.",
    area: "sales",
  },
  delayed_settlement: {
    label: "Late settlement",
    description: "Settled after the contract's window. A cash-flow delay, so ₹ is 0.",
    area: "sales",
  },
  duplicate_refund: {
    label: "Duplicate refund",
    description: "A refund was paid out twice. ₹ is the amount refunded beyond the order's refunds.",
    area: "sales",
  },
  batch_mismatch: {
    label: "Payout differs from batch",
    description: "The bank credit for a settlement batch differs from the batch's net. ₹ is the difference.",
    area: "sales",
  },
  orphan_bank_credit: {
    label: "Unexplained bank credit",
    description: "A gateway credit in the bank that matches no settlement batch. ₹ is the credit.",
    area: "sales",
  },
  unknown_settlement_line: {
    label: "Unknown settlement line",
    description: "The gateway settled a transaction that matches no order. ₹ is its gross amount.",
    area: "sales",
  },
  missing_payout: {
    label: "Missing payout",
    description: "A settlement batch never arrived in the bank. ₹ is the batch's net.",
    area: "sales",
  },
  overdue_payable: {
    label: "Unpaid supplier bill",
    description: "An approved bill with no bank payment 45 days after its date. ₹ is the bill total.",
    area: "payables",
  },
  payment_mismatch: {
    label: "Wrong payment amount",
    description: "A payment names the bill but pays a different amount, not explained by TDS. ₹ is the difference.",
    area: "payables",
  },
  duplicate_payment: {
    label: "Bill paid twice",
    description: "A second bank payment for a bill that is already paid. ₹ is the extra payment.",
    area: "payables",
  },
  unexplained_debit: {
    label: "Unexplained supplier payment",
    description: "A payment to a known supplier that matches none of their bills. ₹ is the payment.",
    area: "payables",
  },
};

export function kindInfo(kind: string): KindInfo {
  return EXCEPTION_KINDS[kind] ?? { label: kind, description: "", area: "sales" };
}

export const AREA_LABEL: Record<Area, string> = {
  sales: "Sales and settlements",
  payables: "Supplier payments",
};

/** The GST rules (rule_failed reasons name one in `field`). */
const RULES: Record<string, string> = {
  supplier_gstin: "Supplier GSTIN is invalid",
  buyer_gstin: "Buyer GSTIN is invalid",
  state_code: "Unknown state code",
  tax_heads: "Wrong tax heads (CGST + SGST vs IGST)",
  line_sum: "Lines don't add up to the total",
  line_tax: "Tax doesn't match the rate",
  grand_total: "Grand total doesn't add up",
  invoice_no: "Invoice number too long",
};

const REASONS: Record<string, string> = {
  duplicate_invoice: "Duplicate of an earlier bill",
  low_confidence: "Unsure reading",
  unreadable_value: "Value couldn't be read",
  evidence_not_found: "Value not found on the invoice",
  llm_refused: "The model declined to read it",
  llm_truncated: "The model's answer was cut off",
  llm_invalid_output: "The model's answer was unusable",
};

/** Which reasons are about the bill itself (red) rather than about reading it (amber). */
export function reasonTone(code: string): "problem" | "check" {
  return code === "rule_failed" || code === "duplicate_invoice" ? "problem" : "check";
}

/** A review reason in words: a failed rule by its rule name, anything else by its code. */
export function reasonLabel(code: string, field: string | null): string {
  if (code === "rule_failed" && field) return RULES[field] ?? `Rule failed: ${field}`;
  return REASONS[code] ?? code;
}

/** The extracted header fields, in the order an invoice prints them. */
export const FIELD_NAMES: Record<string, string> = {
  supplier_name: "Supplier",
  supplier_gstin: "Supplier GSTIN",
  buyer_name: "Buyer",
  buyer_gstin: "Buyer GSTIN",
  invoice_no: "Invoice number",
  invoice_date: "Invoice date",
  place_of_supply: "Place of supply",
  taxable_total: "Taxable value",
  cgst_total: "CGST",
  sgst_total: "SGST",
  igst_total: "IGST",
  round_off: "Round off",
  grand_total: "Grand total",
};

/** Field names as a reviewer reads them: `lines[2]` -> "Line 3", `invoice_no` -> "Invoice number". */
export function fieldLabel(field: string): string {
  const line = /^lines\[(\d+)\](?:\.(.+))?$/.exec(field);
  if (line) {
    const n = Number(line[1]) + 1;
    return line[2] ? `Line ${n} ${line[2].replaceAll("_", " ")}` : `Line ${n}`;
  }
  return FIELD_NAMES[field] ?? field.replaceAll("_", " ");
}

export type Tone = "neutral" | "info" | "good" | "warn" | "bad";

export const EXCEPTION_STATUS: Record<string, { label: string; tone: Tone }> = {
  open: { label: "Open", tone: "warn" },
  in_review: { label: "In review", tone: "info" },
  resolved: { label: "Resolved", tone: "good" },
  ignored: { label: "Ignored", tone: "neutral" },
};

export const INVOICE_STATUS: Record<string, { label: string; tone: Tone }> = {
  needs_review: { label: "Needs review", tone: "warn" },
  extracted: { label: "Ready to approve", tone: "info" },
  approved: { label: "Approved", tone: "good" },
  rejected: { label: "Rejected", tone: "neutral" },
};

export const SEVERITY: Record<string, { label: string; tone: Tone }> = {
  high: { label: "High", tone: "bad" },
  medium: { label: "Medium", tone: "warn" },
  low: { label: "Low", tone: "neutral" },
};

/** The GST rule names, for the rule checklist on an invoice. */
export function ruleLabel(rule: string): string {
  return RULE_NAMES[rule] ?? rule.replaceAll("_", " ");
}

/** Each GST rule as a check that passed or failed, for the checklist. */
const RULE_NAMES: Record<string, string> = {
  supplier_gstin: "Supplier GSTIN valid",
  buyer_gstin: "Buyer GSTIN valid",
  state_code: "State codes known",
  tax_heads: "Tax heads match the supply",
  line_sum: "Lines add up to the total",
  line_tax: "Tax matches each line's rate",
  grand_total: "Grand total adds up",
  invoice_no: "Invoice number ≤ 16 characters",
};
