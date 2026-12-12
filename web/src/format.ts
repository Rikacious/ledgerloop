// Dates for people: "11 Nov 2026", and times in IST, the business's time zone, whatever
// the browser's own zone is.

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/**
 * A calendar date from the APIs ("2026-11-11") as "11 Nov 2026". Parsed as text, not with
 * `new Date`, which would read it as UTC midnight and could show the previous day.
 * Anything that isn't a valid ISO date is returned unchanged.
 */
export function formatDate(iso: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
  if (!m) return iso;
  const [, y, mo, d] = m;
  const month = MONTHS[Number(mo) - 1];
  return month ? `${Number(d)} ${month} ${y}` : iso;
}

const IST = new Intl.DateTimeFormat("en-IN", {
  timeZone: "Asia/Kolkata",
  day: "numeric",
  month: "short",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});

/** An instant ("2026-12-12T05:24:24Z") as "12 Dec 2026, 10:54 IST". */
export function formatDateTime(instant: string): string {
  const t = new Date(instant);
  if (Number.isNaN(t.getTime())) return instant;
  const p = Object.fromEntries(IST.formatToParts(t).map((x) => [x.type, x.value]));
  return `${p.day} ${p.month} ${p.year}, ${p.hour}:${p.minute} IST`;
}

/** Counts with Indian grouping: 123456 -> "1,23,456". */
export function formatCount(n: number): string {
  return n.toLocaleString("en-IN");
}
