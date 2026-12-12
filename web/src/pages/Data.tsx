import { useState } from "react";
import { Link, useSearchParams } from "react-router";
import {
  fetchImports,
  fetchJob,
  fetchRuns,
  importFile,
  startReconciliation,
  type ImportKind,
  type ImportSummary,
  type Job,
} from "../api";
import { FileDrop } from "../components/FileDrop";
import { Problem } from "../components/Problem";
import { Badge, Card, Empty, Pager, Skeleton } from "../components/ui";
import { formatCount, formatDate, formatDateTime } from "../format";
import type { Tone } from "../labels";
import { useAction } from "../useAction";
import { useLoad } from "../useLoad";
import { usePoll } from "../usePoll";

const KINDS: { value: ImportKind; label: string; hint: string }[] = [
  { value: "orders", label: "Orders", hint: "The store's orders export (orders.csv)" },
  { value: "settlements", label: "Settlements", hint: "The payment gateway's settlement report" },
  { value: "bank", label: "Bank statement", hint: "One bank account's statement export" },
];

const kindLabel = (kind: string) => KINDS.find((k) => k.value === kind)?.label ?? kind;

function ImportResult({ r }: { r: ImportSummary }) {
  return (
    <div className="result" aria-live="polite">
      {r.duplicate_file ? (
        <p className="callout callout-info">
          <strong>{r.file_name}</strong> was imported before (import #{r.id}). Nothing new was
          stored.
        </p>
      ) : (
        <p className={`callout ${r.rows_rejected > 0 ? "callout-warn" : "callout-good"}`}>
          <strong>{r.file_name}</strong> imported as #{r.id}: {formatCount(r.rows_inserted)} new rows
          {r.rows_duplicate > 0 && <>, {formatCount(r.rows_duplicate)} already held</>}
          {r.rows_rejected > 0 && <>, {formatCount(r.rows_rejected)} rejected</>}.
        </p>
      )}
      {r.errors.length > 0 && (
        <>
          <h3>Rejected rows</h3>
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th className="num">Line</th>
                  <th>Why</th>
                </tr>
              </thead>
              <tbody>
                {r.errors.slice(0, 10).map((e) => (
                  <tr key={e.line_no}>
                    <td className="num">{e.line_no}</td>
                    <td>{e.reason}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {(r.errors.length > 10 || r.errors_truncated) && (
            <p className="muted small">
              +{formatCount(r.rows_rejected - Math.min(10, r.errors.length))} more rejected rows
            </p>
          )}
        </>
      )}
    </div>
  );
}

function ImportCard({ onImported }: { onImported: () => void }) {
  const [kind, setKind] = useState<ImportKind>("orders");
  const [account, setAccount] = useState("");
  const [file, setFile] = useState<File | null>(null);
  const [result, setResult] = useState<ImportSummary | null>(null);
  const action = useAction();
  const needsAccount = kind === "bank" && account.trim() === "";

  return (
    <Card title="Import a file">
      <form
        className="form"
        onSubmit={async (e) => {
          e.preventDefault();
          if (!file) return;
          const r = await action.run(() => importFile(kind, file, account.trim()));
          if (r) {
            setResult(r);
            setFile(null);
            onImported();
          }
        }}
      >
        <div className="form-row">
          <label>
            What it is
            <select
              value={kind}
              onChange={(e) => {
                setKind(e.target.value as ImportKind);
                action.clear();
              }}
            >
              {KINDS.map((k) => (
                <option key={k.value} value={k.value}>
                  {k.label}
                </option>
              ))}
            </select>
          </label>
          {kind === "bank" && (
            <label>
              Bank account
              <input
                value={account}
                required
                maxLength={64}
                placeholder="for example ACC-0001"
                onChange={(e) => setAccount(e.target.value)}
              />
            </label>
          )}
        </div>
        <p className="muted small">{KINDS.find((k) => k.value === kind)?.hint}. CSV only.</p>
        <FileDrop id="import-file" accept=".csv,text/csv" onFiles={([f]) => setFile(f)}>
          {file ? (
            <>
              <strong>{file.name}</strong> · {formatCount(Math.ceil(file.size / 1024))} KB
            </>
          ) : (
            <>
              <strong>Choose a CSV file</strong> or drop it here
            </>
          )}
        </FileDrop>
        {action.error && <Problem error={action.error} service="recon-engine" />}
        <div className="form-actions">
          <button type="submit" className="primary" disabled={!file || needsAccount || action.busy}>
            {action.busy ? "Importing…" : "Import"}
          </button>
        </div>
      </form>
      {result && <ImportResult r={result} />}
    </Card>
  );
}

function RecentImports() {
  const [cursors, setCursors] = useState<number[]>([0]);
  const before = cursors[cursors.length - 1];
  const [load] = useLoad((s) => fetchImports(before, s), `imports:${before}`);
  return (
    <Card title="Recent imports">
      {load.state === "loading" && <Skeleton rows={4} />}
      {load.state === "error" && <Problem error={load.error} service="recon-engine" />}
      {load.state === "ok" &&
        (load.data.items.length === 0 && cursors.length === 1 ? (
          <Empty title="Nothing imported yet">
            Import the orders, settlements and bank statements for the same period.
          </Empty>
        ) : (
          <>
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>File</th>
                    <th>Kind</th>
                    <th className="num">New rows</th>
                    <th className="num">Rejected</th>
                    <th>When</th>
                  </tr>
                </thead>
                <tbody>
                  {load.data.items.map((i) => (
                    <tr key={i.id}>
                      <td>
                        {i.file_name}
                        <div className="muted small">#{i.id}</div>
                      </td>
                      <td>
                        {kindLabel(i.kind)}
                        {i.account_ref && <div className="muted small mono">{i.account_ref}</div>}
                      </td>
                      <td className="num">{formatCount(i.rows_inserted)}</td>
                      <td className="num">
                        {i.rows_rejected > 0 ? (
                          <Badge tone="warn">{formatCount(i.rows_rejected)}</Badge>
                        ) : (
                          "0"
                        )}
                      </td>
                      <td className="nowrap">{formatDateTime(i.created_at)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <Pager
              cursors={cursors}
              setCursors={setCursors}
              next={load.data.next_before_id}
              shown={`Page ${cursors.length}`}
            />
          </>
        ))}
    </Card>
  );
}

const JOB_STATUS: Record<Job["status"], { label: string; tone: Tone }> = {
  queued: { label: "Waiting for a worker", tone: "neutral" },
  running: { label: "Running", tone: "info" },
  succeeded: { label: "Finished", tone: "good" },
  failed: { label: "Failed", tone: "bad" },
};

function JobStatus({ id, onDone }: { id: number; onDone: () => void }) {
  const load = usePoll(
    (s) => fetchJob(id, s),
    `job:${id}`,
    (j) => j.status === "succeeded" || j.status === "failed",
    onDone,
  );
  if (load === null || load.state === "loading") return <p className="muted">Checking job #{id}…</p>;
  if (load.state === "error") return <Problem error={load.error} service="recon-engine" />;
  const job = load.data;
  const s = JOB_STATUS[job.status];
  return (
    <div className="job" aria-live="polite">
      <Badge tone={s.tone}>{s.label}</Badge>
      <span>
        Job #{job.id}
        {job.status === "running" && job.max_attempts > 1 && (
          <span className="muted">
            {" "}
            · attempt {job.attempts} of {job.max_attempts}
          </span>
        )}
      </span>
      {job.status === "queued" && job.last_error && (
        <span className="muted small">retrying after: {job.last_error}</span>
      )}
      {job.status === "succeeded" && (
        <span>
          Run #{job.result?.run_id} is ready. <Link to="/">See the overview</Link> or{" "}
          <Link to="/exceptions">work the exceptions</Link>.
        </span>
      )}
      {job.status === "failed" && <span className="small">{job.last_error ?? "no error recorded"}</span>}
    </div>
  );
}

function ReconcileCard({ onFinished }: { onFinished: () => void }) {
  const [params, setParams] = useSearchParams();
  const job = Number(params.get("job")) || null;
  const [asOf, setAsOf] = useState("");
  const action = useAction();

  return (
    <Card title="Run a reconciliation">
      <form
        className="form"
        onSubmit={async (e) => {
          e.preventDefault();
          const r = await action.run(() => startReconciliation(asOf || undefined));
          // In the address, so a refresh keeps watching the same job.
          if (r) setParams({ job: String(r.job_id) }, { replace: true });
        }}
      >
        <p className="muted small">
          Matches everything imported so far: orders to settlements, settlements to the bank, and
          supplier bills to payments. It runs on a background worker.
        </p>
        <div className="form-row">
          <label>
            Judge overdue as of (optional)
            <input type="date" value={asOf} onChange={(e) => setAsOf(e.target.value)} />
          </label>
        </div>
        {action.error && <Problem error={action.error} service="recon-engine" />}
        <div className="form-actions">
          <button type="submit" className="primary" disabled={action.busy}>
            {action.busy ? "Starting…" : "Run reconciliation"}
          </button>
        </div>
      </form>
      {job !== null && <JobStatus key={job} id={job} onDone={onFinished} />}
    </Card>
  );
}

const RUN_TONE: Record<string, Tone> = { running: "info", succeeded: "good", failed: "bad" };

function RecentRuns() {
  const [cursors, setCursors] = useState<number[]>([0]);
  const before = cursors[cursors.length - 1];
  const [load] = useLoad((s) => fetchRuns(before, s), `runs:${before}`);
  return (
    <Card title="Recent runs">
      {load.state === "loading" && <Skeleton rows={4} />}
      {load.state === "error" && <Problem error={load.error} service="recon-engine" />}
      {load.state === "ok" &&
        (load.data.items.length === 0 && cursors.length === 1 ? (
          <Empty title="No run yet">Import your files, then run a reconciliation.</Empty>
        ) : (
          <>
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>Run</th>
                    <th>Data up to</th>
                    <th className="num">Orders matched</th>
                    <th className="num">Exceptions</th>
                    <th>Finished</th>
                  </tr>
                </thead>
                <tbody>
                  {load.data.items.map((r) => (
                    <tr key={r.id}>
                      <td>
                        #{r.id}{" "}
                        <Badge tone={RUN_TONE[r.status] ?? "neutral"}>{r.status}</Badge>
                        {r.error && <div className="muted small">{r.error}</div>}
                      </td>
                      <td className="nowrap">{formatDate(r.as_of)}</td>
                      <td className="num">
                        {formatCount(r.orders_matched)} of{" "}
                        {formatCount(r.orders_matched + r.orders_unmatched)}
                      </td>
                      <td className="num">{formatCount(r.exceptions_total)}</td>
                      <td className="nowrap">{r.finished_at ? formatDateTime(r.finished_at) : "–"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <Pager
              cursors={cursors}
              setCursors={setCursors}
              next={load.data.next_before_id}
              shown={`Page ${cursors.length}`}
            />
          </>
        ))}
    </Card>
  );
}

export function Data() {
  // Bumped after an import or a finished run: a new key remounts the list on its first page.
  // Each key is prefixed, since siblings must not share one.
  const [imports, setImports] = useState(0);
  const [runs, setRuns] = useState(0);
  return (
    <>
      <div className="page-head">
        <div>
          <h1>Data</h1>
          <p className="muted">
            Load the period's files, then reconcile. Invoices are uploaded on the{" "}
            <Link to="/invoices">Invoices</Link> page.
          </p>
        </div>
      </div>
      <div className="grid grid-even">
        <ImportCard onImported={() => setImports((v) => v + 1)} />
        <ReconcileCard onFinished={() => setRuns((v) => v + 1)} />
        <RecentImports key={`imports:${imports}`} />
        <RecentRuns key={`runs:${runs}`} />
      </div>
    </>
  );
}
