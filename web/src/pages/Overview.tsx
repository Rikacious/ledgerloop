import { Link } from "react-router";
import { ApiError, fetchInvoices, fetchSummary, query, type KindTotal, type Summary } from "../api";
import { Problem } from "../components/Problem";
import { Card, Empty, Skeleton } from "../components/ui";
import { formatCount, formatDate, formatDateTime } from "../format";
import { AREA_LABEL, kindInfo, type Area } from "../labels";
import { formatPaise, formatRate } from "../money";
import { useLoad } from "../useLoad";

const AT_RISK = "open,in_review";

function Stat({
  label,
  value,
  note,
  to,
  tone,
}: {
  label: string;
  value: string;
  note?: string;
  to?: string;
  tone?: "bad";
}) {
  const body = (
    <>
      <span className="stat-label">{label}</span>
      <span className={`stat-value ${tone ? `stat-${tone}` : ""}`}>{value}</span>
      {note && <span className="stat-note">{note}</span>}
    </>
  );
  return to ? (
    <Link className="stat stat-link" to={to}>
      {body}
    </Link>
  ) : (
    <div className="stat">{body}</div>
  );
}

/** Invoices waiting for a person: counted from one page of up to 200 ("200+" beyond). */
function ReviewStat() {
  const [load] = useLoad((s) => fetchInvoices("needs_review", 0, s, 200), "review-count");
  if (load.state === "loading") return <Stat label="Invoices to review" value="…" />;
  if (load.state === "error")
    return <Stat label="Invoices to review" value="–" note="invoice-extractor not reachable" />;
  const { items, next_after_id } = load.data;
  return (
    <Stat
      label="Invoices to review"
      value={`${formatCount(items.length)}${next_after_id === null ? "" : "+"}`}
      note="Open the review queue →"
      to="/invoices"
    />
  );
}

const ROWS: { key: keyof Summary["match_rate"]; label: string; hint: string }[] = [
  { key: "orders", label: "Orders", hint: "paired with a gateway payment" },
  { key: "batches", label: "Settlement batches", hint: "paired with a bank credit" },
  { key: "payables", label: "Supplier bills", hint: "paired with a bank payment" },
];

function MatchRates({ summary }: { summary: Summary }) {
  return (
    <Card title="Auto-match rate">
      <ul className="rates">
        {ROWS.map(({ key, label, hint }) => {
          const m = summary.match_rate[key];
          const pct = m.eligible > 0 ? (m.matched / m.eligible) * 100 : 0;
          return (
            <li key={key}>
              <div className="rate-head">
                <span>
                  <strong>{label}</strong> <span className="muted">{hint}</span>
                </span>
                <span className="rate">{formatRate(m.matched, m.eligible)}</span>
              </div>
              {/* Decoration: the line below says the same in words. */}
              <div className="bar" aria-hidden="true">
                <div className="bar-fill" style={{ width: `${pct}%` }} />
              </div>
              <div className="muted small">
                {formatCount(m.matched)} of {formatCount(m.eligible)} matched,{" "}
                {formatCount(m.eligible - m.matched)} not
              </div>
            </li>
          );
        })}
      </ul>
    </Card>
  );
}

/** Exceptions still at risk, by kind and grouped by area, largest ₹ first. */
function AtRisk({ summary }: { summary: Summary }) {
  const groups = new Map<Area, [string, KindTotal][]>();
  for (const [kind, t] of Object.entries(summary.at_risk.by_kind)) {
    const area = kindInfo(kind).area;
    groups.set(area, [...(groups.get(area) ?? []), [kind, t]]);
  }
  const areas = (["sales", "payables"] as Area[]).filter((a) => groups.has(a));
  return (
    <Card
      title="Money at risk, by problem"
      actions={<Link to={`/exceptions${query({ status: AT_RISK })}`}>View all →</Link>}
    >
      {areas.length === 0 ? (
        <Empty title="Nothing open in this run">Every exception is resolved or ignored.</Empty>
      ) : (
        <table className="kinds">
          <thead>
            <tr>
              <th>Problem</th>
              <th className="num">Open</th>
              <th className="num">₹ at stake</th>
            </tr>
          </thead>
          {areas.map((area) => (
            <tbody key={area}>
              <tr className="group-row">
                <th colSpan={3} scope="colgroup">
                  {AREA_LABEL[area]}
                </th>
              </tr>
              {groups
                .get(area)!
                .sort(([ka, a], [kb, b]) => b.delta_paise - a.delta_paise || ka.localeCompare(kb))
                .map(([kind, t]) => (
                  <tr key={kind}>
                    <td>
                      <Link
                        to={`/exceptions${query({ kind, status: AT_RISK })}`}
                        title={kindInfo(kind).description}
                      >
                        {kindInfo(kind).label}
                      </Link>
                    </td>
                    <td className="num">{formatCount(t.count)}</td>
                    <td className="num">{formatPaise(t.delta_paise)}</td>
                  </tr>
                ))}
            </tbody>
          ))}
          <tfoot>
            <tr>
              <th scope="row">Total</th>
              <td className="num">{formatCount(summary.at_risk.count)}</td>
              <td className="num">{formatPaise(summary.at_risk.delta_paise)}</td>
            </tr>
          </tfoot>
        </table>
      )}
    </Card>
  );
}

export function Overview() {
  const [load, reload] = useLoad((s) => fetchSummary(s), "summary");

  const head = (
    <div className="page-head">
      <div>
        <h1>Overview</h1>
        <p className="muted">
          {load.state === "ok" ? (
            <>
              Reconciliation run #{load.data.run.id} · data up to{" "}
              {formatDate(load.data.run.as_of)}
              {load.data.run.finished_at && <> · finished {formatDateTime(load.data.run.finished_at)}</>}
            </>
          ) : (
            "The latest reconciliation run"
          )}
        </p>
      </div>
      <button onClick={reload}>Refresh</button>
    </div>
  );

  if (load.state === "error") {
    const noRun = load.error instanceof ApiError && load.error.status === 404;
    return (
      <>
        {head}
        <div className="stats">
          <ReviewStat />
        </div>
        {noRun ? (
          <Empty title="No reconciliation run yet">
            Import orders, settlements and bank statements, then start a run, or run{" "}
            <code>bash scripts/demo.sh</code>.
          </Empty>
        ) : (
          <Problem error={load.error} service="recon-engine" />
        )}
      </>
    );
  }

  const s = load.state === "ok" ? load.data : null;
  return (
    <>
      {head}
      <div className="stats">
        <Stat
          label="Money at risk"
          value={s ? formatPaise(s.at_risk.delta_paise) : "…"}
          note={s ? `in ${formatCount(s.at_risk.count)} open exceptions` : undefined}
          to={`/exceptions${query({ status: AT_RISK })}`}
          tone="bad"
        />
        <Stat
          label="Orders auto-matched"
          value={s ? formatRate(s.match_rate.orders.matched, s.match_rate.orders.eligible) : "…"}
          note={s ? `${formatCount(s.match_rate.orders.matched)} of ${formatCount(s.match_rate.orders.eligible)}` : undefined}
        />
        <Stat
          label="Supplier bills paid"
          value={s ? formatRate(s.match_rate.payables.matched, s.match_rate.payables.eligible) : "…"}
          note={s ? `${formatCount(s.match_rate.payables.matched)} of ${formatCount(s.match_rate.payables.eligible)} matched to a payment` : undefined}
        />
        <ReviewStat />
      </div>
      {s ? (
        <div className="grid">
          <AtRisk summary={s} />
          <MatchRates summary={s} />
        </div>
      ) : (
        <div className="grid">
          <Card title="Money at risk, by problem">
            <Skeleton rows={8} />
          </Card>
          <Card title="Auto-match rate">
            <Skeleton rows={3} />
          </Card>
        </div>
      )}
    </>
  );
}
