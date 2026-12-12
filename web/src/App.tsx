import { ApiError, fetchSummary } from "./api";
import { formatCount, formatDate, formatDateTime } from "./format";
import { formatPaise } from "./money";
import { Exceptions } from "./panels/Exceptions";
import { MatchRate } from "./panels/MatchRate";
import { Problem } from "./panels/Problem";
import { ReviewQueue } from "./panels/ReviewQueue";
import { useLoad } from "./useLoad";

function Recon() {
  const [load, reload] = useLoad((s) => fetchSummary(s), "summary");
  if (load.state === "loading") return <p className="muted">Loading the latest run…</p>;
  if (load.state === "error") {
    if (load.error instanceof ApiError && load.error.status === 404) {
      return (
        <p className="empty">
          No reconciliation run yet. Import files and <code>POST /reconciliations</code>, or run{" "}
          <code>bash scripts/demo.sh</code>.
        </p>
      );
    }
    return <Problem error={load.error} service="recon-engine" />;
  }
  const s = load.data;
  return (
    <>
      <div className="run-line">
        Run <strong>#{s.run.id}</strong> · data up to <strong>{formatDate(s.run.as_of)}</strong>
        {s.run.finished_at && <> · finished {formatDateTime(s.run.finished_at)}</>}
        <span className="at-risk">
          {formatPaise(s.at_risk.delta_paise)} at risk in {formatCount(s.at_risk.count)}{" "}
          open exceptions
        </span>
        <button onClick={reload}>Refresh</button>
      </div>
      <div className="grid">
        <MatchRate summary={s} />
        <Exceptions summary={s} />
      </div>
    </>
  );
}

export function App() {
  return (
    <main>
      <header>
        <h1>LedgerLoop</h1>
        <p className="muted">Reconciliation and payables, from the latest run</p>
      </header>
      <Recon />
      <ReviewQueue />
    </main>
  );
}
