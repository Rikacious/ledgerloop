import { describe, expect, it } from "vitest";
import { formatCount, formatDate, formatDateTime } from "./format";

describe("formatDate", () => {
  it.each([
    ["2026-11-11", "11 Nov 2026"],
    ["2026-01-05", "5 Jan 2026"],
    ["2026-12-31", "31 Dec 2026"],
    ["2026-13-01", "2026-13-01"],
    ["11/11/2026", "11/11/2026"],
  ])("%s -> %s", (iso, want) => {
    expect(formatDate(iso)).toBe(want);
  });
});

describe("formatDateTime", () => {
  it("shows the instant in IST, whatever the browser's zone", () => {
    expect(formatDateTime("2026-12-12T05:24:24Z")).toBe("12 Dec 2026, 10:54 IST");
  });

  it("rolls over to the next IST day", () => {
    expect(formatDateTime("2026-12-31T19:00:00Z")).toBe("1 Jan 2027, 00:30 IST");
  });

  it("returns a value it can't parse unchanged", () => {
    expect(formatDateTime("not a time")).toBe("not a time");
  });
});

it("groups counts the Indian way", () => {
  expect(formatCount(123456)).toBe("1,23,456");
});
