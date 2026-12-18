import type { Category, ColumnId, Download, Queue, SortState } from "../api/types";

/** What the left tree has selected. */
export type TreeNode =
  | { kind: "all" }
  | { kind: "unfinished" }
  | { kind: "finished" }
  | { kind: "queue"; id: number }
  | { kind: "category"; id: number };

export const nodeKey = (n: TreeNode): string => (n.kind === "queue" || n.kind === "category" ? `${n.kind}:${n.id}` : n.kind);

export function extensionOf(fileName: string): string {
  const i = fileName.lastIndexOf(".");
  return i > 0 ? fileName.slice(i + 1).toLowerCase() : "";
}

/** Category of a download: explicit id wins, otherwise by file extension. */
export function categoryOf(d: Download, cats: Category[], extra: Record<string, string> = {}): Category | undefined {
  if (d.categoryId != null) {
    const c = cats.find((x) => x.id === d.categoryId);
    if (c) return c;
  }
  const ext = extensionOf(d.fileName);
  if (!ext) return undefined;
  return cats.find((c) => `${c.extensions} ${extra[String(c.id)] ?? ""}`.split(/\s+/).includes(ext));
}

export function matchesNode(d: Download, node: TreeNode, cats: Category[], extra: Record<string, string> = {}): boolean {
  switch (node.kind) {
    case "all": return true;
    case "unfinished": return d.status !== "completed";
    case "finished": return d.status === "completed";
    case "queue": return d.queueId === node.id;
    case "category": return categoryOf(d, cats, extra)?.id === node.id;
  }
}

export function matchesSearch(d: Download, q: string): boolean {
  const s = q.trim().toLowerCase();
  if (!s) return true;
  return d.fileName.toLowerCase().includes(s) || d.url.toLowerCase().includes(s) || d.description.toLowerCase().includes(s);
}

export function filterDownloads(
  list: Download[], node: TreeNode, search: string, cats: Category[], extra: Record<string, string> = {},
): Download[] {
  return list.filter((d) => matchesNode(d, node, cats, extra) && matchesSearch(d, search));
}

export function countFor(list: Download[], node: TreeNode, cats: Category[], extra: Record<string, string> = {}): number {
  return list.reduce((n, d) => n + (matchesNode(d, node, cats, extra) ? 1 : 0), 0);
}

export type SortKey = ColumnId;
export type { SortState };

const statusRank: Record<Download["status"], number> = { downloading: 0, queued: 1, paused: 2, failed: 3, completed: 4 };

function sortValue(d: Download, key: SortKey): number | string {
  switch (key) {
    case "fileName": return d.fileName.toLowerCase();
    case "size": return d.size ?? -1;
    case "downloaded": return d.downloaded;
    case "status": return statusRank[d.status];
    case "timeLeft": return d.size != null && d.speedBps > 0 ? (d.size - d.downloaded) / d.speedBps : Number.POSITIVE_INFINITY;
    case "speed": return d.speedBps;
    case "connections": return d.connections ?? 0;
    case "added": return d.createdAt;
    case "finished": return d.finishedAt ?? -1;
    case "lastTry": return d.lastTry;
    case "saveTo": return d.savePath.toLowerCase();
    case "url": return d.url.toLowerCase();
    case "description": return d.description.toLowerCase();
  }
}

/** Text columns sort A→Z first; numbers and dates biggest/newest first. */
export const firstDir = (key: SortKey): SortState["dir"] =>
  key === "fileName" || key === "saveTo" || key === "url" || key === "description" || key === "status" ? "asc" : "desc";

/** Stable sort; ties fall back to id so rows never jump around between ticks. */
export function sortDownloads(list: Download[], sort: SortState | null): Download[] {
  if (!sort) return list;
  const sign = sort.dir === "asc" ? 1 : -1;
  return [...list].sort((a, b) => {
    const x = sortValue(a, sort.key);
    const y = sortValue(b, sort.key);
    const c = x < y ? -1 : x > y ? 1 : 0;
    return c !== 0 ? c * sign : a.id - b.id;
  });
}

export const queueName = (queues: Queue[], id: number) => queues.find((q) => q.id === id)?.name ?? String(id);
