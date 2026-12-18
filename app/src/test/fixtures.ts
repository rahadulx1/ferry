import type { Download } from "../api/types";

export function dl(p: Partial<Download> & { id: number }): Download {
  return {
    url: `https://example.com/${p.fileName ?? "f.bin"}`,
    referrer: null, fileName: `file${p.id}.bin`, savePath: `/dl/file${p.id}.bin`, size: 1000, downloaded: 0,
    status: "queued", error: null, categoryId: null, queueId: 1, createdAt: 1_700_000_000, finishedAt: null,
    speedBps: 0, lastTry: 1_700_000_000_000, description: "", ...p,
  };
}
