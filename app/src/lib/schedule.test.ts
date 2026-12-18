import { describe, expect, it } from "vitest";
import { DEFAULT_SCHEDULE, parseSchedule, serializeSchedule, validateSchedule } from "./schedule";
import { fromDraft, resetTab, toDraft, validateDraft } from "./options";
import { DEFAULT_PREFS } from "../api/types";

describe("schedule json", () => {
  it("round-trips", () => {
    const s = { enabled: true, start: "01:30", stop: "06:00", days: [5, 1, 3] };
    expect(parseSchedule(serializeSchedule(s))).toEqual({ ...s, days: [1, 3, 5] });
  });
  it("falls back to defaults on null, garbage or bad fields", () => {
    expect(parseSchedule(null)).toEqual(DEFAULT_SCHEDULE);
    expect(parseSchedule("{nope")).toEqual(DEFAULT_SCHEDULE);
    const p = parseSchedule('{"enabled":true,"start":"25:00","stop":"7pm","days":[1,1,9,"x"]}');
    expect(p).toEqual({ enabled: true, start: "23:00", stop: null, days: [1] });
  });
  it("validates times and days", () => {
    expect(validateSchedule({ ...DEFAULT_SCHEDULE })).toBeNull();
    expect(validateSchedule({ ...DEFAULT_SCHEDULE, start: "9:00" })).toBe("start");
    expect(validateSchedule({ ...DEFAULT_SCHEDULE, enabled: true, days: [] })).toBe("days");
  });
});

describe("options draft", () => {
  const core = { downloadDir: "/d", connections: 8, perHostCap: 8, speedLimit: 2048, maxParallel: 4, proxy: null, userAgent: null };
  it("validates numeric ranges, folder and manual proxy", () => {
    const d = toDraft(core, DEFAULT_PREFS);
    expect(validateDraft(d)).toEqual({});
    d.core.connections = 99;
    d.core.downloadDir = " ";
    d.prefs.proxyMode = "manual";
    d.proxyUrl = "not a proxy";
    expect(Object.keys(validateDraft(d)).sort()).toEqual(["connections", "downloadDir", "proxyUrl"]);
    d.proxyUrl = "http://proxy.local:8080";
    expect(validateDraft(d).proxyUrl).toBeUndefined();
  });
  it("folds back to kilobytes <-> bytes and proxy only in manual mode", () => {
    const d = toDraft(core, DEFAULT_PREFS);
    expect(d.speedLimitKb).toBe(2);
    d.speedLimitKb = 100;
    d.proxyUrl = "http://x:1";
    expect(fromDraft(d).core).toMatchObject({ speedLimit: 102400, proxy: null });
    d.prefs.proxyMode = "manual";
    expect(fromDraft(d).core.proxy).toBe("http://x:1");
  });
  it("resets a single tab", () => {
    const d = toDraft(core, { ...DEFAULT_PREFS, soundOnComplete: false, theme: "dark" });
    const r = resetTab(d, "sounds", core);
    expect(r.prefs.soundOnComplete).toBe(true);
    expect(r.prefs.theme).toBe("dark");
  });
});
