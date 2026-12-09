// Money arrives as integer paise (JSON numbers). It is formatted with integer arithmetic
// only: no float ever touches an amount. JSON numbers are exact up to 2^53 - 1 paise
// (about ₹90 lakh crore); anything larger is refused rather than shown wrong.

/** 12345678 -> "1,23,456" (Indian grouping: last 3 digits, then groups of 2). */
export function groupIndian(digits: string): string {
  if (digits.length <= 3) return digits;
  const last3 = digits.slice(-3);
  let rest = digits.slice(0, -3);
  const groups: string[] = [];
  while (rest.length > 2) {
    groups.unshift(rest.slice(-2));
    rest = rest.slice(0, -2);
  }
  if (rest) groups.unshift(rest);
  return `${groups.join(",")},${last3}`;
}

/** Integer paise -> "₹1,23,456.78"; negatives as "-₹12.50". */
export function formatPaise(paise: number): string {
  if (!Number.isSafeInteger(paise)) {
    throw new RangeError(`not an exact paise amount: ${paise}`);
  }
  const sign = paise < 0 ? "-" : "";
  const abs = Math.abs(paise);
  const rupees = Math.floor(abs / 100);
  const fraction = String(abs % 100).padStart(2, "0");
  return `${sign}₹${groupIndian(String(rupees))}.${fraction}`;
}

/**
 * matched / eligible as a percentage with 2 decimals, rounded half up, in integers:
 * "99.52%". "n/a" when nothing is eligible.
 */
export function formatRate(matched: number, eligible: number): string {
  if (eligible <= 0) return "n/a";
  // Hundredths of a percent: round(matched * 10000 / eligible), half up.
  const bp = Math.floor((matched * 20000 + eligible) / (2 * eligible));
  return `${Math.floor(bp / 100)}.${String(bp % 100).padStart(2, "0")}%`;
}
