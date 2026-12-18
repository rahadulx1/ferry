import { describe, expect, it } from "vitest";
import { etaSeconds, formatEta, formatSize, formatSpeed, percent } from "./format";

describe("formatSize", () => {
  it("formats bytes through terabytes", () => {
    expect(formatSize(0, "en")).toBe("0 B");
    expect(formatSize(1023, "en")).toBe("1,023 B");
    expect(formatSize(1536, "en")).toBe("1.5 KB");
    expect(formatSize(5 * 1024 * 1024, "en")).toBe("5.0 MB");
    expect(formatSize(150 * 1024 * 1024, "en")).toBe("150 MB");
    expect(formatSize(2.5 * 1024 ** 3, "en")).toBe("2.50 GB");
    expect(formatSize(3 * 1024 ** 4, "en")).toBe("3.00 TB");
  });
  it("renders unknown sizes as a dash", () => {
    expect(formatSize(null)).toBe("—");
    expect(formatSize(-1)).toBe("—");
    expect(formatSize(NaN)).toBe("—");
  });
  it("formats speed and hides zero", () => {
    expect(formatSpeed(2048, "en")).toBe("2.0 KB/s");
    expect(formatSpeed(0)).toBe("");
  });
});

describe("formatEta", () => {
  it("covers seconds, minutes, hours and days", () => {
    expect(formatEta(0)).toBe("0s");
    expect(formatEta(45)).toBe("45s");
    expect(formatEta(192)).toBe("3m 12s");
    expect(formatEta(3720)).toBe("1h 02m");
    expect(formatEta(90_000)).toBe("1d 1h");
  });
  it("is a dash when unknown", () => {
    expect(formatEta(null)).toBe("—");
    expect(formatEta(Infinity)).toBe("—");
    expect(formatEta(-5)).toBe("—");
  });
  it("derives seconds from size and speed", () => {
    expect(etaSeconds(1000, 200, 100)).toBe(8);
    expect(etaSeconds(1000, 200, 0)).toBeNull();
    expect(etaSeconds(null, 200, 100)).toBeNull();
    expect(etaSeconds(100, 500, 10)).toBe(0);
  });
});

describe("percent", () => {
  it("clamps and handles unknown size", () => {
    expect(percent(200, 50)).toBe(25);
    expect(percent(100, 500)).toBe(100);
    expect(percent(null, 5)).toBe(0);
    expect(percent(0, 0)).toBe(0);
  });
});
