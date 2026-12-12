// Small building blocks shared by the pages.
import type { ReactNode } from "react";
import type { Tone } from "../labels";

export function Badge({ tone = "neutral", children }: { tone?: Tone; children: ReactNode }) {
  return <span className={`badge badge-${tone}`}>{children}</span>;
}

export function Card({
  title,
  actions,
  children,
  className = "",
}: {
  title?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={`card ${className}`}>
      {(title || actions) && (
        <div className="card-head">
          {title && <h2>{title}</h2>}
          {actions && <div className="card-actions">{actions}</div>}
        </div>
      )}
      {children}
    </section>
  );
}

/** Grey bars in the shape of a table while it loads, so the page doesn't jump. */
export function Skeleton({ rows = 5 }: { rows?: number }) {
  return (
    <div className="skeleton" aria-busy="true" aria-label="Loading">
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} className="skeleton-row" />
      ))}
    </div>
  );
}

export function Empty({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="empty">
      <p className="empty-title">{title}</p>
      {children && <p className="muted">{children}</p>}
    </div>
  );
}

/** Previous / next over keyset pages: `cursors` is the stack of `after_id`s seen so far. */
export function Pager({
  cursors,
  setCursors,
  next,
  shown,
}: {
  cursors: number[];
  setCursors: (c: number[]) => void;
  next: number | null;
  shown: string;
}) {
  return (
    <div className="pager">
      <span className="muted">{shown}</span>
      <button disabled={cursors.length === 1} onClick={() => setCursors(cursors.slice(0, -1))}>
        ← Previous
      </button>
      <button disabled={next === null} onClick={() => next !== null && setCursors([...cursors, next])}>
        Next →
      </button>
    </div>
  );
}
