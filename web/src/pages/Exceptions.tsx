import { useState } from "react";
import { useSearchParams } from "react-router";
import { fetchExceptions, fetchHistory, type ExceptionRow } from "../api";
import { Drawer } from "../components/Drawer";
import { Problem } from "../components/Problem";
import { Badge, Card, Empty, Pager, Skeleton } from "../components/ui";
import { formatDate, formatDateTime } from "../format";
import {
  AREA_LABEL,
  EXCEPTION_KINDS,
  EXCEPTION_STATUS,
  SEVERITY,
  kindInfo,
  type Area,
} from "../labels";
import { formatPaise } from "../money";
import { useLoad } from "../useLoad";

const STATUS_FILTERS: { value: string; label: string }[] = [
  { value: "open,in_review", label: "At risk (open + in review)" },
  { value: "open", label: "Open" },
  { value: "in_review", label: "In review" },
  { value: "resolved", label: "Resolved" },
  { value: "ignored", label: "Ignored" },
  { value: "", label: "All statuses" },
];

/** The reference a person would search for first: the order, the batch, the bank row. */
function reference(e: ExceptionRow): string {
  return (
    e.order_ref ??
    e.settlement_id ??
    e.bank_ref ??
    (e.payable_id !== null ? `Bill #${e.payable_id}` : null) ??
    e.payment_id ??
    e.txn_id ??
    "–"
  );
}

function StatusBadge({ status }: { status: string }) {
  const s = EXCEPTION_STATUS[status] ?? { label: status, tone: "neutral" as const };
  return <Badge tone={s.tone}>{s.label}</Badge>;
}

function HistoryList({ id }: { id: number }) {
  const [load] = useLoad((s) => fetchHistory(id, s), `history:${id}`);
  if (load.state === "loading") return <Skeleton rows={2} />;
  if (load.state === "error") return <Problem error={load.error} service="recon-engine" />;
  if (load.data.events.length === 0)
    return <p className="muted">No changes yet: open since it was found.</p>;
  return (
    <ol className="timeline">
      {load.data.events.map((ev) => (
        <li key={ev.id}>
          <div>
            <StatusBadge status={ev.from_status} /> → <StatusBadge status={ev.to_status} />
            {ev.assignee && <span className="muted"> · {ev.assignee}</span>}
          </div>
          {ev.note && <p>{ev.note}</p>}
          <div className="muted small">{formatDateTime(ev.created_at)}</div>
        </li>
      ))}
    </ol>
  );
}

function Detail({ e, onClose }: { e: ExceptionRow; onClose: () => void }) {
  const info = kindInfo(e.kind);
  const refs: [string, string | number | null][] = [
    ["Order", e.order_ref],
    ["Payment", e.payment_id],
    ["Gateway transaction", e.txn_id],
    ["Settlement batch", e.settlement_id],
    ["Bank reference (UTR)", e.bank_ref],
    ["Bank date", e.bank_date && formatDate(e.bank_date)],
    ["Supplier bill", e.payable_id !== null ? `#${e.payable_id}` : null],
  ];
  return (
    <Drawer title={info.label} subtitle={AREA_LABEL[info.area]} onClose={onClose}>
      <div className="detail-amount">
        <span className="muted">At stake</span>
        <strong>{formatPaise(e.delta_paise)}</strong>
        <StatusBadge status={e.status} />
        <Badge tone={SEVERITY[e.severity]?.tone}>{SEVERITY[e.severity]?.label ?? e.severity} severity</Badge>
      </div>
      {info.description && <p>{info.description}</p>}
      <p className="detail-text">{e.detail}</p>
      <h3>References</h3>
      <dl className="facts">
        {refs
          .filter(([, v]) => v !== null && v !== "")
          .map(([k, v]) => (
            <div key={k}>
              <dt>{k}</dt>
              <dd>{v}</dd>
            </div>
          ))}
        <div>
          <dt>Business date</dt>
          <dd>{e.business_date ? formatDate(e.business_date) : "–"}</dd>
        </div>
        <div>
          <dt>Assigned to</dt>
          <dd>{e.assignee ?? "nobody"}</dd>
        </div>
        <div>
          <dt>Key</dt>
          <dd>
            <code>{e.exception_key}</code>
          </dd>
        </div>
      </dl>
      <h3>History</h3>
      <HistoryList id={e.id} />
    </Drawer>
  );
}

function List({ kind, status }: { kind: string; status: string }) {
  const [cursors, setCursors] = useState<number[]>([0]);
  const after = cursors[cursors.length - 1];
  const [load, reload] = useLoad(
    (s) => fetchExceptions({ kind, status }, after, s),
    `exceptions:${kind}:${status}:${after}`,
  );
  const [open, setOpen] = useState<ExceptionRow | null>(null);

  return (
    <Card
      title={load.state === "ok" ? `Run #${load.data.run_id}` : "Exceptions"}
      actions={<button onClick={reload}>Refresh</button>}
    >
      {load.state === "loading" && <Skeleton rows={8} />}
      {load.state === "error" && <Problem error={load.error} service="recon-engine" />}
      {load.state === "ok" &&
        (load.data.exceptions.length === 0 && cursors.length === 1 ? (
          <Empty title="No exceptions match these filters">
            Try another status, or all kinds.
          </Empty>
        ) : (
          <>
            <div className="table-wrap">
              <table className="rows">
                <thead>
                  <tr>
                    <th>Problem</th>
                    <th>Reference</th>
                    <th>Date</th>
                    <th className="num">₹ at stake</th>
                    <th>Severity</th>
                    <th>Status</th>
                  </tr>
                </thead>
                <tbody>
                  {load.data.exceptions.map((e) => (
                    <tr key={e.id}>
                      <td>
                        <button className="row-link" onClick={() => setOpen(e)}>
                          {kindInfo(e.kind).label}
                        </button>
                      </td>
                      <td className="mono">{reference(e)}</td>
                      <td className="nowrap">{e.business_date ? formatDate(e.business_date) : "–"}</td>
                      <td className="num">{formatPaise(e.delta_paise)}</td>
                      <td>
                        <Badge tone={SEVERITY[e.severity]?.tone}>
                          {SEVERITY[e.severity]?.label ?? e.severity}
                        </Badge>
                      </td>
                      <td>
                        <StatusBadge status={e.status} />
                      </td>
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
      {open && <Detail e={open} onClose={() => setOpen(null)} />}
    </Card>
  );
}

export function Exceptions() {
  const [params, setParams] = useSearchParams();
  const kind = params.get("kind") ?? "";
  // No status in the URL means "at risk", the view a person usually wants.
  const status = params.get("status") ?? "open,in_review";
  const set = (k: string, v: string) => {
    const next = new URLSearchParams(params);
    next.set(k, v);
    setParams(next);
  };
  const byArea = (area: Area) =>
    Object.entries(EXCEPTION_KINDS).filter(([, i]) => i.area === area);

  return (
    <>
      <div className="page-head">
        <div>
          <h1>Exceptions</h1>
          <p className="muted">Problems found by the latest reconciliation run</p>
        </div>
      </div>
      <div className="filters">
        <label>
          Problem
          <select value={kind} onChange={(e) => set("kind", e.target.value)}>
            <option value="">All problems</option>
            {(["sales", "payables"] as Area[]).map((area) => (
              <optgroup key={area} label={AREA_LABEL[area]}>
                {byArea(area).map(([k, i]) => (
                  <option key={k} value={k}>
                    {i.label}
                  </option>
                ))}
              </optgroup>
            ))}
          </select>
        </label>
        <label>
          Status
          <select value={status} onChange={(e) => set("status", e.target.value)}>
            {STATUS_FILTERS.map((f) => (
              <option key={f.value} value={f.value}>
                {f.label}
              </option>
            ))}
          </select>
        </label>
      </div>
      {/* A new filter starts again from the first page. */}
      <List key={`${kind}|${status}`} kind={kind} status={status} />
    </>
  );
}
