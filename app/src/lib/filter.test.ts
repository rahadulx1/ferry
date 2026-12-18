import { describe, expect, it } from "vitest";
import { dl } from "../test/fixtures";
import type { Category } from "../api/types";
import { categoryOf, countFor, filterDownloads, nodeKey, sortDownloads } from "./filter";

const cats: Category[] = [
  { id: 1, name: "Compressed", extensions: "zip rar", folder: "" },
  { id: 2, name: "Video", extensions: "mp4 mkv", folder: "" },
];
const list = [
  dl({ id: 1, fileName: "a.zip", status: "completed", size: 500, queueId: 1 }),
  dl({ id: 2, fileName: "B.MP4", status: "downloading", size: 9000, downloaded: 1000, speedBps: 100, queueId: 2 }),
  dl({ id: 3, fileName: "c.txt", status: "paused", size: null, queueId: 1, description: "tax docs" }),
  dl({ id: 4, fileName: "d.mkv", status: "failed", size: 100, queueId: 2 }),
];

describe("category filtering", () => {
  it("classifies by extension case-insensitively and by extra extensions", () => {
    expect(categoryOf(list[1], cats)?.id).toBe(2);
    expect(categoryOf(list[2], cats)).toBeUndefined();
    expect(categoryOf(list[2], cats, { "1": "txt" })?.id).toBe(1);
  });
  it("an explicit category id wins over the extension", () => {
    expect(categoryOf(dl({ id: 9, fileName: "x.zip", categoryId: 2 }), cats)?.id).toBe(2);
  });
  it("filters by tree node", () => {
    const ids = (n: Parameters<typeof filterDownloads>[1]) => filterDownloads(list, n, "", cats).map((d) => d.id);
    expect(ids({ kind: "all" })).toEqual([1, 2, 3, 4]);
    expect(ids({ kind: "unfinished" })).toEqual([2, 3, 4]);
    expect(ids({ kind: "finished" })).toEqual([1]);
    expect(ids({ kind: "queue", id: 2 })).toEqual([2, 4]);
    expect(ids({ kind: "category", id: 2 })).toEqual([2, 4]);
  });
  it("combines node and search, matching name, url and description", () => {
    expect(filterDownloads(list, { kind: "all" }, "tax", cats).map((d) => d.id)).toEqual([3]);
    expect(filterDownloads(list, { kind: "unfinished" }, "MKV", cats).map((d) => d.id)).toEqual([4]);
    expect(filterDownloads(list, { kind: "finished" }, "mkv", cats)).toEqual([]);
    expect(filterDownloads(list, { kind: "all" }, "  ", cats)).toHaveLength(4);
  });
  it("counts and keys nodes", () => {
    expect(countFor(list, { kind: "category", id: 2 }, cats)).toBe(2);
    expect(nodeKey({ kind: "queue", id: 3 })).toBe("queue:3");
    expect(nodeKey({ kind: "all" })).toBe("all");
  });
});

describe("sortDownloads", () => {
  const names = (s: Parameters<typeof sortDownloads>[1]) => sortDownloads(list, s).map((d) => d.id);
  it("sorts by name case-insensitively in both directions", () => {
    expect(names({ key: "fileName", dir: "asc" })).toEqual([1, 2, 3, 4]);
    expect(names({ key: "fileName", dir: "desc" })).toEqual([4, 3, 2, 1]);
  });
  it("sorts by size with unknown sizes first when ascending", () => {
    expect(names({ key: "size", dir: "asc" })).toEqual([3, 4, 1, 2]);
  });
  it("sorts by status rank (active first)", () => {
    expect(names({ key: "status", dir: "asc" })).toEqual([2, 3, 4, 1]);
  });
  it("sorts by time left with idle rows last", () => {
    expect(names({ key: "timeLeft", dir: "asc" })[0]).toBe(2);
  });
  it("does not mutate input and null sort keeps order", () => {
    const copy = [...list];
    sortDownloads(list, { key: "size", dir: "desc" });
    expect(list).toEqual(copy);
    expect(sortDownloads(list, null)).toBe(list);
  });
  it("breaks ties by id", () => {
    const same = [dl({ id: 5, size: 1 }), dl({ id: 2, size: 1 })];
    expect(sortDownloads(same, { key: "size", dir: "desc" }).map((d) => d.id)).toEqual([2, 5]);
  });
});
