import { useState } from "react";
import { fetchInvoice, fetchQueue, type QueueItem } from "../api";
import { formatDate } from "../format";
import { fieldLabel, reasonLabel } from "../labels";
import { formatPaise } from "../money";
import { useLoad } from "../useLoad";
import { Problem } from "./Problem";

function Reasons({ id }: { id: number }) {
  const [load] = useLoad((s) => fetchInvoice(id, s), `invoice:${id}`);
  if (load.state === "loading") return <p className="muted">Loading reasons…</p>;
  if (load.state === "error") return <Problem error={load.error} />;
  return (
    <ul className="reasons">
      {load.data.reasons.map((r, i) => (
        <li key={i}>
          <strong>{reasonLabel(r.code, r.field)}</strong>
          {r.field && r.code !== "rule_failed" && <span className="muted"> · {fieldLabel(r.field)}</span>}
          {r.detail && <>: {r.detail}</>}
        </li>
      ))}
    </ul>
  );
}

function Row({ item }: { item: QueueItem }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <tr className="clickable" onClick={() => setOpen(!open)} aria-expanded={open}>
        <td className="num">{item.id}</td>
        <td>{item.supplier_gstin ?? <span className="muted">unread</span>}</td>
        <td>{item.invoice_no_norm ?? "–"}</td>
        <td>{item.invoice_date ? formatDate(item.invoice_date) : "–"}</td>
        <td className="num">
          {item.grand_total_paise === null ? "–" : formatPaise(item.grand_total_paise)}
        </td>
        <td className="num">
          {item.reason_count}
          {item.duplicate_of !== null && (
            <span className="tag" title={`duplicate of invoice ${item.duplicate_of}`}>
              dup #{item.duplicate_of}
            </span>
          )}
        </td>
      </tr>
      {open && (
        <tr className="detail">
          <td colSpan={6}>
            <Reasons id={item.id} />
          </td>
        </tr>
      )}
    </>
  );
}

export function ReviewQueue() {
  // Keyset pages: the cursors seen so far, so "previous" is just popping one.
  const [cursors, setCursors] = useState<number[]>([0]);
  const after = cursors[cursors.length - 1];
  const [load, reload] = useLoad((s) => fetchQueue(after, s), `queue:${after}`);

  return (
    <section className="panel wide">
      <div className="panel-head">
        <h2>Invoice review queue</h2>
        <button onClick={reload}>Refresh</button>
      </div>
      {load.state === "loading" && <p className="muted">Loading…</p>}
      {load.state === "error" && <Problem error={load.error} service="invoice-extractor" />}
      {load.state === "ok" &&
        (load.data.items.length === 0 && cursors.length === 1 ? (
          <p className="empty">No invoice is waiting for review.</p>
        ) : (
          <>
            <table>
              <thead>
                <tr>
                  <th className="num">#</th>
                  <th>Supplier GSTIN</th>
                  <th>Invoice no</th>
                  <th>Date</th>
                  <th className="num">Total</th>
                  <th className="num">Reasons</th>
                </tr>
              </thead>
              <tbody>
                {load.data.items.map((item) => (
                  <Row key={item.id} item={item} />
                ))}
              </tbody>
            </table>
            <div className="pager">
              <button disabled={cursors.length === 1} onClick={() => setCursors(cursors.slice(0, -1))}>
                ← Previous
              </button>
              <button
                disabled={load.data.next_after_id === null || load.data.items.length === 0}
                onClick={() => setCursors([...cursors, load.data.next_after_id!])}
              >
                Next →
              </button>
            </div>
          </>
        ))}
    </section>
  );
}
