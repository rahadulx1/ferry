import type { CoreEvent, Download } from "../api/types";

export type DownloadMap = Record<number, Download>;

export const toMap = (list: Download[]): DownloadMap => Object.fromEntries(list.map((d) => [d.id, d]));

export type ProgressEvent = Extract<CoreEvent, { type: "progress" }>;

/** Apply a batch of (already coalesced) progress events. Unknown ids are ignored. */
export function applyProgress(state: DownloadMap, batch: ProgressEvent[], at: number): DownloadMap {
  if (batch.length === 0) return state;
  const next = { ...state };
  for (const e of batch) {
    const d = next[e.id];
    if (!d) continue;
    next[e.id] = {
      ...d,
      downloaded: e.downloaded,
      size: e.total ?? d.size,
      speedBps: e.speed_bps,
      connections: e.connections ?? d.connections,
      lastTry: at,
    };
  }
  return next;
}

/** Apply one non-progress event. `added` needs the row fetched by the caller, so it is a no-op here. */
export function applyEvent(state: DownloadMap, e: Exclude<CoreEvent, { type: "progress" }>, at: number): DownloadMap {
  switch (e.type) {
    case "status": {
      const d = state[e.id];
      if (!d) return state;
      const done = e.status === "completed";
      return {
        ...state,
        [e.id]: {
          ...d,
          status: e.status,
          error: e.error,
          speedBps: e.status === "downloading" ? d.speedBps : 0,
          downloaded: done && d.size != null ? d.size : d.downloaded,
          finishedAt: done ? Math.floor(at / 1000) : d.finishedAt,
          lastTry: at,
        },
      };
    }
    case "removed": {
      if (!(e.id in state)) return state;
      const next = { ...state };
      delete next[e.id];
      return next;
    }
    default:
      return state;
  }
}
