import { useState } from "react";
import type { KindTotal, Summary } from "../api";
import { formatCount } from "../format";
import { kindInfo } from "../labels";
import { formatPaise } from "../money";

type Scope = "at_risk" | "all";

/** Totals per kind: open + in_review, or every status. Sorted by ₹ at stake, largest first. */
function byKind(summary: Summary, scope: Scope): [string, KindTotal][] {
  const rows: Record<string, KindTotal> =
    scope === "at_risk" ? { ...summary.at_risk.by_kind } : {};
  if (scope === "all") {
    for (const e of summary.exceptions) {
      const t = (rows[e.kind] ??= { count: 0, delta_paise: 0 });
      t.count += e.count;
      t.delta_paise += e.delta_paise;
    }
  }
  return Object.entries(rows).sort(
    ([ka, a], [kb, b]) => b.delta_paise - a.delta_paise || ka.localeCompare(kb),
  );
}

export function Exceptions({ summary }: { summary: Summary }) {
  const [scope, setScope] = useState<Scope>("at_risk");
  const rows = byKind(summary, scope);
  const total = rows.reduce(
    (t, [, k]) => ({ count: t.count + k.count, delta_paise: t.delta_paise + k.delta_paise }),
    { count: 0, delta_paise: 0 },
  );
  return (
    <section className="panel">
      <div className="panel-head">
        <h2>Exceptions by kind</h2>
        <label>
          Show{" "}
          <select value={scope} onChange={(e) => setScope(e.target.value as Scope)}>
            <option value="at_risk">open + in review</option>
            <option value="all">all statuses</option>
          </select>
        </label>
      </div>
      {rows.length === 0 ? (
        <p className="empty">Nothing {scope === "at_risk" ? "open" : "found"} in this run.</p>
      ) : (
        <table>
          <thead>
            <tr>
              <th>Kind</th>
              <th className="num">Count</th>
              <th className="num">₹ at stake</th>
            </tr>
          </thead>
          <tbody>
            {rows.map(([kind, t]) => (
              <tr key={kind}>
                <td title={kindInfo(kind).description}>{kindInfo(kind).label}</td>
                <td className="num">{formatCount(t.count)}</td>
                <td className="num">{formatPaise(t.delta_paise)}</td>
              </tr>
            ))}
          </tbody>
          <tfoot>
            <tr>
              <th>Total</th>
              <td className="num">{formatCount(total.count)}</td>
              <td className="num">{formatPaise(total.delta_paise)}</td>
            </tr>
          </tfoot>
        </table>
      )}
    </section>
  );
}
