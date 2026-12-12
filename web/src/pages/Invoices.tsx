import { useState } from "react";
import { useSearchParams } from "react-router";
import { fetchInvoice, fetchInvoices, type InvoiceDetail, type QueueItem, type ReadValue } from "../api";
import { Drawer } from "../components/Drawer";
import { Problem } from "../components/Problem";
import { Badge, Card, Empty, Pager, Skeleton } from "../components/ui";
import { formatDate, formatDateTime } from "../format";
import {
  FIELD_NAMES,
  INVOICE_STATUS,
  fieldLabel,
  reasonLabel,
  reasonTone,
  ruleLabel,
} from "../labels";
import { formatPaise } from "../money";
import { useLoad } from "../useLoad";

const TABS: { value: string; label: string }[] = [
  { value: "needs_review", label: "Needs review" },
  { value: "extracted", label: "Ready to approve" },
  { value: "approved", label: "Approved" },
  { value: "rejected", label: "Rejected" },
  { value: "", label: "All" },
];

function StatusBadge({ status }: { status: string }) {
  const s = INVOICE_STATUS[status] ?? { label: status, tone: "neutral" as const };
  return <Badge tone={s.tone}>{s.label}</Badge>;
}

/** The first reason in words, and how many more: enough to triage without opening it. */
function Why({ item }: { item: QueueItem }) {
  if (item.reasons.length === 0) return <span className="muted">–</span>;
  const [first, ...rest] = item.reasons;
  return (
    <span className="why">
      <Badge tone={reasonTone(first.code) === "problem" ? "bad" : "warn"}>
        {reasonLabel(first.code, first.field)}
      </Badge>
      {rest.length > 0 && <span className="muted"> +{rest.length} more</span>}
    </span>
  );
}

function Confidence({ c }: { c: ReadValue["confidence"] }) {
  if (c === "high") return <span className="muted small">high</span>;
  return <Badge tone={c === "low" ? "bad" : "warn"}>{c}</Badge>;
}

function Body({ inv }: { inv: InvoiceDetail }) {
  const f = inv.fields;
  const lines = f?.lines ?? [];
  return (
    <>
      <div className="detail-amount">
        <span className="muted">Total</span>
        <strong>
          {inv.bill.grand_total_paise === null ? "–" : formatPaise(inv.bill.grand_total_paise)}
        </strong>
        <StatusBadge status={inv.status} />
      </div>
      {inv.duplicate_of !== null && (
        <p className="callout callout-bad">
          The same bill (supplier, number and financial year) as invoice #{inv.duplicate_of}.
        </p>
      )}

      <h3>Why it needs a person</h3>
      {inv.reasons.length === 0 ? (
        <p className="muted">Nothing: every check passed.</p>
      ) : (
        <ul className="reasons">
          {inv.reasons.map((r, i) => (
            <li key={i} className={`reason reason-${reasonTone(r.code)}`}>
              <strong>{reasonLabel(r.code, r.field)}</strong>
              {r.field && r.code !== "rule_failed" && (
                <span className="muted"> · {fieldLabel(r.field)}</span>
              )}
              {r.detail && <div className="small">{r.detail}</div>}
            </li>
          ))}
        </ul>
      )}

      <h3>What was read</h3>
      {f === null ? (
        <p className="muted">Nothing could be read from this file.</p>
      ) : (
        <div className="table-wrap">
          <table className="fields">
            <thead>
              <tr>
                <th>Field</th>
                <th>Value</th>
                <th>Confidence</th>
                <th>Printed as</th>
              </tr>
            </thead>
            <tbody>
              {Object.keys(FIELD_NAMES)
                .filter((k) => k in f)
                .map((k) => {
                  const r = f[k] as ReadValue;
                  const value =
                    r.value && k === "invoice_date" ? formatDate(r.value) : r.value;
                  return (
                    <tr key={k}>
                      <th scope="row">{fieldLabel(k)}</th>
                      <td>{value ?? <span className="muted">not printed</span>}</td>
                      <td>
                        <Confidence c={r.confidence} />
                      </td>
                      <td className="muted mono small">{r.evidence ?? ""}</td>
                    </tr>
                  );
                })}
            </tbody>
          </table>
        </div>
      )}

      {lines.length > 0 && (
        <>
          <h3>Lines</h3>
          <div className="table-wrap">
            <table className="fields">
              <thead>
                <tr>
                  <th>Description</th>
                  <th>HSN</th>
                  <th className="num">Taxable</th>
                  <th className="num">Rate</th>
                  <th className="num">CGST</th>
                  <th className="num">SGST</th>
                  <th className="num">IGST</th>
                </tr>
              </thead>
              <tbody>
                {lines.map((l, i) => (
                  <tr key={i}>
                    <td>{l.description}</td>
                    <td className="mono">{l.hsn ?? "–"}</td>
                    <td className="num">{l.taxable}</td>
                    <td className="num">{l.rate}</td>
                    <td className="num">{l.cgst ?? "–"}</td>
                    <td className="num">{l.sgst ?? "–"}</td>
                    <td className="num">{l.igst ?? "–"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}

      {inv.rules && (
        <>
          <h3>GST checks</h3>
          <ul className="checks">
            {inv.rules.map((r) => (
              <li key={r.rule} className={r.passed ? "pass" : "fail"}>
                <span aria-hidden="true">{r.passed ? "✓" : "✕"}</span>{" "}
                <span className="sr-only">{r.passed ? "Passed:" : "Failed:"}</span>
                {ruleLabel(r.rule)}
                {!r.passed && r.detail && <div className="small muted">{r.detail}</div>}
              </li>
            ))}
          </ul>
        </>
      )}

      <h3>File</h3>
      <dl className="facts">
        <div>
          <dt>File</dt>
          <dd>{inv.file_name}</dd>
        </div>
        <div>
          <dt>Uploaded</dt>
          <dd>{formatDateTime(inv.created_at)}</dd>
        </div>
        {inv.extraction?.model && (
          <div>
            <dt>Read by</dt>
            <dd>
              {inv.extraction.model}
              {inv.extraction.latency_ms !== null &&
                ` in ${(inv.extraction.latency_ms / 1000).toFixed(1)} s`}
              {inv.extraction.cache_hit ? " (cached)" : ""}
            </dd>
          </div>
        )}
      </dl>
    </>
  );
}

function Detail({ item, onClose }: { item: QueueItem; onClose: () => void }) {
  const [load] = useLoad((s) => fetchInvoice(item.id, s), `invoice:${item.id}`);
  return (
    <Drawer
      title={item.supplier_name ?? item.supplier_gstin ?? `Invoice #${item.id}`}
      subtitle={
        <>
          {item.invoice_no_norm ?? "no invoice number"}
          {item.invoice_date && <> · {formatDate(item.invoice_date)}</>}
          {item.supplier_gstin && <> · GSTIN {item.supplier_gstin}</>}
        </>
      }
      onClose={onClose}
    >
      {load.state === "loading" && <Skeleton rows={10} />}
      {load.state === "error" && <Problem error={load.error} service="invoice-extractor" />}
      {load.state === "ok" && <Body inv={load.data} />}
    </Drawer>
  );
}

function List({ status }: { status: string }) {
  const [cursors, setCursors] = useState<number[]>([0]);
  const after = cursors[cursors.length - 1];
  const [load, reload] = useLoad(
    (s) => fetchInvoices(status, after, s),
    `invoices:${status}:${after}`,
  );
  const [open, setOpen] = useState<QueueItem | null>(null);
  const tab = TABS.find((t) => t.value === status);

  return (
    <Card title={tab?.label ?? "Invoices"} actions={<button onClick={reload}>Refresh</button>}>
      {load.state === "loading" && <Skeleton rows={8} />}
      {load.state === "error" && <Problem error={load.error} service="invoice-extractor" />}
      {load.state === "ok" &&
        (load.data.items.length === 0 && cursors.length === 1 ? (
          <Empty title={status === "needs_review" ? "No invoice is waiting for review" : "No invoices here"}>
            {status === "needs_review" ? "Every uploaded invoice passed its checks." : null}
          </Empty>
        ) : (
          <>
            <div className="table-wrap">
              <table className="rows">
                <thead>
                  <tr>
                    <th>Supplier</th>
                    <th>Invoice no</th>
                    <th>Date</th>
                    <th className="num">Total</th>
                    <th>{status === "needs_review" ? "Why" : "Status"}</th>
                  </tr>
                </thead>
                <tbody>
                  {load.data.items.map((item) => (
                    <tr key={item.id}>
                      <td>
                        <button className="row-link" onClick={() => setOpen(item)}>
                          {item.supplier_name ?? (
                            <span className="muted">supplier not read</span>
                          )}
                        </button>
                        <div className="muted small mono">{item.supplier_gstin ?? "–"}</div>
                      </td>
                      <td className="mono">
                        {item.invoice_no_norm ?? "–"}
                        {item.duplicate_of !== null && (
                          <span className="after">
                            <Badge tone="bad">duplicate of #{item.duplicate_of}</Badge>
                          </span>
                        )}
                      </td>
                      <td className="nowrap">{item.invoice_date ? formatDate(item.invoice_date) : "–"}</td>
                      <td className="num">
                        {item.grand_total_paise === null ? "–" : formatPaise(item.grand_total_paise)}
                      </td>
                      <td>{status === "needs_review" ? <Why item={item} /> : <StatusBadge status={item.status} />}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <Pager
              cursors={cursors}
              setCursors={setCursors}
              next={load.data.next_after_id}
              shown={`Page ${cursors.length}`}
            />
          </>
        ))}
      {open && <Detail item={open} onClose={() => setOpen(null)} />}
    </Card>
  );
}

export function Invoices() {
  const [params, setParams] = useSearchParams();
  // No status in the URL is the review queue; "all" lists every status.
  const raw = params.get("status");
  const status = raw === null ? "needs_review" : raw === "all" ? "" : raw;
  return (
    <>
      <div className="page-head">
        <div>
          <h1>Invoices</h1>
          <p className="muted">Supplier GST invoices read by the extractor, and why any need a person</p>
        </div>
      </div>
      <div className="tabs" role="tablist" aria-label="Invoice status">
        {TABS.map((t) => (
          <button
            key={t.value}
            role="tab"
            aria-selected={t.value === status}
            className={t.value === status ? "active" : ""}
            onClick={() => setParams(t.value === "needs_review" ? {} : { status: t.value || "all" })}
          >
            {t.label}
          </button>
        ))}
      </div>
      <List key={status || "all"} status={status} />
    </>
  );
}
