import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { dl } from "../test/fixtures";
import { applyEvent, applyProgress, toMap } from "./reducer";
import { createProgressBuffer } from "./throttle";
import type { ProgressEvent } from "./reducer";

const prog = (id: number, downloaded: number): ProgressEvent => ({ type: "progress", id, downloaded, total: 1000, speed_bps: 50 });

describe("reducer", () => {
  const base = toMap([dl({ id: 1, size: 1000, status: "downloading" }), dl({ id: 2 })]);
  it("applies progress and ignores unknown ids", () => {
    const next = applyProgress(base, [prog(1, 300), prog(99, 5)], 42);
    expect(next[1]).toMatchObject({ downloaded: 300, speedBps: 50, lastTry: 42 });
    expect(next[99]).toBeUndefined();
    expect(base[1].downloaded).toBe(0); // immutable
  });
  it("keeps the same reference for an empty batch", () => {
    expect(applyProgress(base, [], 1)).toBe(base);
  });
  it("status completed fills in the size and zeroes the speed", () => {
    const s = applyProgress(base, [prog(1, 900)], 1);
    const next = applyEvent(s, { type: "status", id: 1, status: "completed", error: null }, 5000);
    expect(next[1]).toMatchObject({ status: "completed", downloaded: 1000, speedBps: 0, finishedAt: 5 });
  });
  it("records failure text and removes rows", () => {
    const failed = applyEvent(base, { type: "status", id: 2, status: "failed", error: "boom" }, 1);
    expect(failed[2]).toMatchObject({ status: "failed", error: "boom" });
    const gone = applyEvent(base, { type: "removed", id: 2 }, 1);
    expect(Object.keys(gone)).toEqual(["1"]);
    expect(applyEvent(base, { type: "removed", id: 77 }, 1)).toBe(base);
  });
});

describe("progress throttle", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("delivers at most 4 batches per second and keeps only the newest sample per id", () => {
    const batches: ProgressEvent[][] = [];
    const buf = createProgressBuffer((b) => batches.push(b), 250);
    // 100 events per second for 1 s across two downloads
    for (let i = 0; i < 100; i++) {
      buf.push(prog(1, i));
      buf.push(prog(2, i * 2));
      vi.advanceTimersByTime(10);
    }
    expect(batches.length).toBeLessThanOrEqual(4);
    expect(batches.length).toBeGreaterThanOrEqual(3);
    for (const b of batches) expect(b).toHaveLength(2);
    const last = batches[batches.length - 1];
    expect(last.find((e) => e.id === 1)!.downloaded).toBeGreaterThan(80);
    buf.dispose();
  });
  it("is idle when nothing arrives and restarts the timer on the next event", () => {
    const flush = vi.fn();
    const buf = createProgressBuffer(flush, 250);
    vi.advanceTimersByTime(2000);
    expect(flush).not.toHaveBeenCalled();
    buf.push(prog(1, 1));
    vi.advanceTimersByTime(249);
    expect(flush).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(flush).toHaveBeenCalledTimes(1);
  });
  it("discard drops a pending sample and flush() forces delivery", () => {
    const flush = vi.fn();
    const buf = createProgressBuffer(flush, 250);
    buf.push(prog(1, 1));
    buf.discard(1);
    vi.advanceTimersByTime(300);
    expect(flush).not.toHaveBeenCalled();
    buf.push(prog(2, 1));
    buf.flush();
    expect(flush).toHaveBeenCalledTimes(1);
  });
});

describe("connection count", () => {
  it("progress events carry how many connections are open", () => {
    const state = toMap([dl({ id: 1, status: "downloading" })]);
    const next = applyProgress(state, [{ type: "progress", id: 1, downloaded: 5, total: 10, speed_bps: 0, connections: 0 }], 1);
    expect(next[1].connections).toBe(0);
  });
});
