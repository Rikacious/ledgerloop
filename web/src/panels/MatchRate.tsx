import type { Matched, Summary } from "../api";
import { formatRate } from "../money";

const ROWS: { key: keyof Summary["match_rate"]; label: string; hint: string }[] = [
  { key: "orders", label: "Orders", hint: "paired with a gateway payment line" },
  { key: "batches", label: "Settlement batches", hint: "paired with a bank credit" },
  { key: "payables", label: "Supplier payables", hint: "paired with a bank debit" },
];

function Bar({ m }: { m: Matched }) {
  // Width only; the exact figure is printed beside it.
  const pct = m.eligible > 0 ? (m.matched / m.eligible) * 100 : 0;
  return (
    <div className="bar" aria-hidden="true">
      <div className="bar-fill" style={{ width: `${pct}%` }} />
    </div>
  );
}

export function MatchRate({ summary }: { summary: Summary }) {
  return (
    <section className="panel">
      <h2>Auto-match rate</h2>
      <table className="rates">
        <tbody>
          {ROWS.map(({ key, label, hint }) => {
            const m = summary.match_rate[key];
            return (
              <tr key={key}>
                <th scope="row">
                  {label}
                  <small>{hint}</small>
                </th>
                <td className="num rate">{formatRate(m.matched, m.eligible)}</td>
                <td className="bar-cell">
                  <Bar m={m} />
                </td>
                <td className="num muted">
                  {m.matched.toLocaleString("en-IN")} / {m.eligible.toLocaleString("en-IN")}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </section>
  );
}
