import { useState } from "react";
import { useSearchParams } from "react-router";
import {
  ApiError,
  approveInvoice,
  correctInvoice,
  fetchInvoice,
  fetchInvoices,
  rejectInvoice,
  uploadInvoice,
  type InvoiceDetail,
  type QueueItem,
  type Reason,
  type ReadValue,
} from "../api";
import { Drawer } from "../components/Drawer";
import { Problem } from "../components/Problem";
import { Badge, Card, Empty, Pager, Skeleton } from "../components/ui";
import { FileDrop } from "../components/FileDrop";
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
import { useAction } from "../useAction";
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

const OPEN = ["needs_review", "extracted"];

const EVENT_LABEL: Record<string, string> = {
  uploaded: "Uploaded",
  corrected: "Corrected",
  approved: "Approved",
  rejected: "Rejected",
  sent: "Sent to recon-engine",
  send_failed: "Sending failed, will retry",
};

/** The reasons a 409 from approve carries, or none. */
function openReasons(error: Error | null): Reason[] {
  if (!(error instanceof ApiError) || error.status !== 409) return [];
  const detail = (error.body as { detail?: { reasons?: Reason[] } } | undefined)?.detail;
  return detail?.reasons ?? [];
}

/**
 * The header fields as editable values. Saving sends every field changed here plus every
 * field a reason points at: having looked at a flagged value and left it, the reviewer
 * confirms it as read, which is how the API clears a doubt.
 */
function CorrectForm({
  inv,
  onSaved,
  onCancel,
}: {
  inv: InvoiceDetail;
  onSaved: (inv: InvoiceDetail) => void;
  onCancel: () => void;
}) {
  const f = inv.fields;
  const original = (k: string) => (f && k in f ? (f[k] as ReadValue).value : null) ?? "";
  const [values, setValues] = useState<Record<string, string>>(() =>
    Object.fromEntries(Object.keys(FIELD_NAMES).map((k) => [k, original(k)])),
  );
  const flagged = new Set(
    inv.reasons.map((r) => r.field).filter((x): x is string => !!x && x in FIELD_NAMES),
  );
  const action = useAction();
  const payload = Object.fromEntries(
    Object.keys(FIELD_NAMES)
      .filter((k) => values[k] !== original(k) || flagged.has(k))
      .map((k) => [k, values[k].trim() === "" ? null : values[k].trim()]),
  );

  return (
    <form
      className="form"
      onSubmit={async (ev) => {
        ev.preventDefault();
        const saved = await action.run(() => correctInvoice(inv.id, payload));
        if (saved) onSaved(saved);
      }}
    >
      <p className="muted small">
        Type the value as printed on the invoice; leave it empty if it isn't printed. Saving
        also confirms the flagged fields{flagged.size > 0 ? " (highlighted)" : ""} as shown.
      </p>
      <div className="table-wrap">
        <table className="fields">
          <tbody>
            {Object.keys(FIELD_NAMES).map((k) => (
              <tr key={k} className={flagged.has(k) ? "flagged" : ""}>
                <th scope="row">
                  <label htmlFor={`field-${k}`}>{fieldLabel(k)}</label>
                </th>
                <td>
                  <input
                    id={`field-${k}`}
                    aria-label={fieldLabel(k)}
                    value={values[k]}
                    placeholder="not printed"
                    onChange={(ev) => setValues({ ...values, [k]: ev.target.value })}
                  />
                </td>
                <td className="muted mono small">
                  {f && k in f ? ((f[k] as ReadValue).evidence ?? "") : ""}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {action.error && <Problem error={action.error} service="invoice-extractor" />}
      <div className="form-actions">
        <button type="button" onClick={onCancel} disabled={action.busy}>
          Cancel
        </button>
        <button
          type="submit"
          className="primary"
          disabled={action.busy || Object.keys(payload).length === 0}
        >
          {action.busy ? "Saving…" : "Save and re-check"}
        </button>
      </div>
    </form>
  );
}

function RejectForm({
  inv,
  onSaved,
  onCancel,
}: {
  inv: InvoiceDetail;
  onSaved: (inv: InvoiceDetail) => void;
  onCancel: () => void;
}) {
  const [reason, setReason] = useState("");
  const action = useAction();
  return (
    <form
      className="form"
      onSubmit={async (ev) => {
        ev.preventDefault();
        const saved = await action.run(() => rejectInvoice(inv.id, reason.trim()));
        if (saved) onSaved(saved);
      }}
    >
      <label>
        Why reject it?
        <textarea
          rows={2}
          required
          value={reason}
          placeholder="For example: a duplicate of invoice #16, or not our bill"
          onChange={(ev) => setReason(ev.target.value)}
        />
      </label>
      {action.error && <Problem error={action.error} service="invoice-extractor" />}
      <div className="form-actions">
        <button type="button" onClick={onCancel} disabled={action.busy}>
          Cancel
        </button>
        <button type="submit" className="danger" disabled={action.busy || !reason.trim()}>
          {action.busy ? "Rejecting…" : "Reject invoice"}
        </button>
      </div>
    </form>
  );
}

function Body({
  initial,
  onChanged,
}: {
  initial: InvoiceDetail;
  onChanged: () => void;
}) {
  // The invoice as last returned: every action answers with the updated invoice.
  const [inv, setInv] = useState(initial);
  const [mode, setMode] = useState<"view" | "correct" | "reject">("view");
  const approve = useAction();
  const saved = (next: InvoiceDetail) => {
    setInv(next);
    setMode("view");
    approve.clear();
    onChanged();
  };
  const f = inv.fields;
  const lines = f?.lines ?? [];
  const blocking = openReasons(approve.error);
  return (
    <>
      <div className="detail-amount">
        <span className="muted">Total</span>
        <strong>
          {inv.bill.grand_total_paise === null ? "–" : formatPaise(inv.bill.grand_total_paise)}
        </strong>
        <StatusBadge status={inv.status} />
      </div>

      {OPEN.includes(inv.status) && mode === "view" && (
        <div className="actions">
          <button
            className="primary"
            disabled={approve.busy || inv.status !== "extracted"}
            onClick={async () => {
              const next = await approve.run(() => approveInvoice(inv.id));
              if (next) saved(next);
            }}
          >
            {approve.busy ? "Approving…" : "Approve"}
          </button>
          <button onClick={() => setMode("correct")}>Correct fields</button>
          <button className="danger-outline" onClick={() => setMode("reject")}>
            Reject
          </button>
          {inv.status === "needs_review" && (
            <span className="muted small">
              Approve is possible once nothing is in doubt: correct the fields, or confirm them
              as read.
            </span>
          )}
        </div>
      )}
      {approve.error && (
        <div>
          <Problem error={approve.error} service="invoice-extractor" />
          {blocking.length > 0 && (
            <ul className="reasons">
              {blocking.map((r, i) => (
                <li key={i} className={`reason reason-${reasonTone(r.code)}`}>
                  {reasonLabel(r.code, r.field)}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
      {inv.status === "approved" && (
        <p className="callout callout-good">
          Approved. It is queued for recon-engine, which matches it against bank payments.
        </p>
      )}
      {mode === "reject" && (
        <RejectForm inv={inv} onSaved={saved} onCancel={() => setMode("view")} />
      )}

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
      {mode === "correct" ? (
        <CorrectForm inv={inv} onSaved={saved} onCancel={() => setMode("view")} />
      ) : f === null ? (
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

      <h3>History</h3>
      <ol className="timeline">
        {inv.events.map((ev, i) => (
          <li key={i}>
            <strong>{EVENT_LABEL[ev.event] ?? ev.event}</strong>
            {ev.actor && <span className="muted"> by {ev.actor}</span>}
            {typeof ev.detail.reason === "string" && ev.detail.reason && (
              <p>{ev.detail.reason}</p>
            )}
            <div className="muted small">{formatDateTime(ev.at)}</div>
          </li>
        ))}
      </ol>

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

function Detail({
  item,
  onClose,
  onChanged,
}: {
  item: QueueItem;
  onClose: () => void;
  onChanged: () => void;
}) {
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
      {load.state === "ok" && <Body initial={load.data} onChanged={onChanged} />}
    </Drawer>
  );
}

/** The list row for an invoice just uploaded, so its panel can open from the upload panel. */
function itemOf(d: InvoiceDetail): QueueItem {
  const name = d.fields?.supplier_name;
  return {
    id: d.id,
    status: d.status,
    file_name: d.file_name,
    supplier_gstin: d.bill.supplier_gstin,
    supplier_name: name && !Array.isArray(name) ? name.value : null,
    invoice_no_norm: d.bill.invoice_no,
    invoice_date: d.bill.invoice_date,
    grand_total_paise: d.bill.grand_total_paise,
    duplicate_of: d.duplicate_of,
    reasons: d.reasons.map(({ code, field }) => ({ code, field })),
    reason_count: d.reasons.length,
  };
}

type Upload =
  | { name: string; state: "waiting" | "uploading" }
  | { name: string; state: "done"; invoice: InvoiceDetail; created: boolean }
  | { name: string; state: "failed"; error: string };

/** What went wrong with one file, in words a reviewer can act on. */
function uploadError(e: unknown): string {
  if (!(e instanceof ApiError)) return String(e);
  if (e.status === 0) return "The extractor is not reachable";
  if (e.status === 413) return "Larger than the 10 MB limit";
  if (e.status === 415) return "Not a PDF, JPEG or PNG file";
  if (e.status === 503) return `The model is busy; try this file again later (${e.message})`;
  if (e.status === 502) return `The model call failed: ${e.message}`;
  return e.message;
}

/**
 * Uploads the chosen files one at a time: the extractor reads each with the LLM before it
 * answers, so one at a time keeps a free-tier model under its rate limit and makes each
 * file's outcome clear.
 */
function UploadDrawer({
  onClose,
  onOpen,
  onUploaded,
}: {
  onClose: () => void;
  onOpen: (item: QueueItem) => void;
  onUploaded: () => void;
}) {
  const [uploads, setUploads] = useState<Upload[]>([]);
  const busy = uploads.some((u) => u.state === "waiting" || u.state === "uploading");

  const start = async (files: File[]) => {
    const offset = uploads.length;
    setUploads((u) => [...u, ...files.map((f) => ({ name: f.name, state: "waiting" as const }))]);
    const set = (i: number, u: Upload) =>
      setUploads((all) => all.map((old, j) => (j === offset + i ? u : old)));
    for (const [i, file] of files.entries()) {
      set(i, { name: file.name, state: "uploading" });
      try {
        const { invoice, created } = await uploadInvoice(file);
        set(i, { name: file.name, state: "done", invoice, created });
        onUploaded();
      } catch (e) {
        set(i, { name: file.name, state: "failed", error: uploadError(e) });
      }
    }
  };

  return (
    <Drawer title="Upload invoices" subtitle="Supplier GST invoices: PDF, JPEG or PNG, up to 10 MB each" onClose={onClose}>
      <FileDrop
        id="invoice-files"
        accept=".pdf,.jpg,.jpeg,.png,application/pdf,image/jpeg,image/png"
        multiple
        onFiles={(files) => void start(files)}
      >
        <strong>Choose invoice files</strong> or drop them here
      </FileDrop>
      <p className="muted small">
        Each file is read by the model and checked against the GST rules before the next one
        starts.{busy && " Files already sent finish even if you close this panel."}
      </p>
      {uploads.length > 0 && (
        <ul className="uploads" aria-live="polite">
          {uploads.map((u, i) => (
            <li key={i} className="upload">
              <span className="upload-name">{u.name}</span>
              {u.state === "waiting" && <span className="muted small">waiting</span>}
              {u.state === "uploading" && <Badge tone="info">reading…</Badge>}
              {u.state === "failed" && <span className="upload-error">{u.error}</span>}
              {u.state === "done" && (
                <>
                  {u.created ? (
                    <StatusBadge status={u.invoice.status} />
                  ) : (
                    <Badge tone="neutral">already uploaded</Badge>
                  )}
                  <button className="link" onClick={() => onOpen(itemOf(u.invoice))}>
                    Open #{u.invoice.id}
                  </button>
                </>
              )}
            </li>
          ))}
        </ul>
      )}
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
  const [uploading, setUploading] = useState(false);
  // Changed while a panel was open: the list reloads when the panel closes.
  const [changed, setChanged] = useState(false);
  const tab = TABS.find((t) => t.value === status);
  const closed = () => {
    if (changed) {
      setChanged(false);
      reload();
    }
  };

  return (
    <Card
      title={tab?.label ?? "Invoices"}
      actions={
        <>
          <button onClick={reload}>Refresh</button>
          <button className="primary" onClick={() => setUploading(true)}>
            Upload invoices
          </button>
        </>
      }
    >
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
      {open && (
        <Detail
          item={open}
          onChanged={() => setChanged(true)}
          onClose={() => {
            setOpen(null);
            closed();
          }}
        />
      )}
      {uploading && (
        <UploadDrawer
          onUploaded={() => setChanged(true)}
          onOpen={(item) => {
            setUploading(false);
            setOpen(item);
          }}
          onClose={() => {
            setUploading(false);
            closed();
          }}
        />
      )}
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
