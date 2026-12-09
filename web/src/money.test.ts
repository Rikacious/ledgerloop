import { describe, expect, it } from "vitest";
import { formatPaise, formatRate, groupIndian } from "./money";

describe("groupIndian", () => {
  it.each([
    ["0", "0"],
    ["999", "999"],
    ["1000", "1,000"],
    ["100000", "1,00,000"],
    ["12345678", "1,23,45,678"],
    ["1000000000", "1,00,00,00,000"],
  ])("%s -> %s", (input, want) => {
    expect(groupIndian(input)).toBe(want);
  });
});

describe("formatPaise", () => {
  it("formats zero and small amounts", () => {
    expect(formatPaise(0)).toBe("₹0.00");
    expect(formatPaise(5)).toBe("₹0.05");
    expect(formatPaise(99)).toBe("₹0.99");
    expect(formatPaise(100)).toBe("₹1.00");
  });

  it("uses lakh and crore grouping", () => {
    expect(formatPaise(12_345_678)).toBe("₹1,23,456.78");
    expect(formatPaise(1_00_00_000_00)).toBe("₹1,00,00,000.00"); // ₹1 crore
  });

  it("keeps the sign", () => {
    expect(formatPaise(-1250)).toBe("-₹12.50");
  });

  it("is exact at the largest safe integer", () => {
    expect(formatPaise(Number.MAX_SAFE_INTEGER)).toBe("₹9,00,71,99,25,47,409.91");
  });

  it("refuses anything that isn't an exact integer", () => {
    expect(() => formatPaise(1.5)).toThrow(RangeError);
    expect(() => formatPaise(Number.MAX_SAFE_INTEGER + 1)).toThrow(RangeError);
    expect(() => formatPaise(Number.NaN)).toThrow(RangeError);
  });
});

describe("formatRate", () => {
  it("rounds half up to hundredths of a percent", () => {
    expect(formatRate(99515, 100000)).toBe("99.52%"); // 99.515 -> 99.52
    expect(formatRate(1, 3)).toBe("33.33%");
    expect(formatRate(2, 3)).toBe("66.67%");
    expect(formatRate(10, 10)).toBe("100.00%");
    expect(formatRate(0, 10)).toBe("0.00%");
  });

  it("says n/a when nothing is eligible", () => {
    expect(formatRate(0, 0)).toBe("n/a");
  });
});
