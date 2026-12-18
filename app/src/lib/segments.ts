import type { Download } from "../api/types";

export interface SegmentView {
  index: number;
  /** 0..1 start and length within the file */
  start: number;
  length: number;
  /** 0..1 of this segment already downloaded */
  done: number;
}

/**
 * Approximate per-connection view for the progress bar. The engine does not publish its
 * segment map to the UI yet, so the downloaded prefix is spread over equal slices.
 */
export function segmentsFor(d: Pick<Download, "size" | "downloaded" | "status">, count = 8): SegmentView[] {
  const frac = d.size && d.size > 0 ? Math.min(1, d.downloaded / d.size) : 0;
  return Array.from({ length: count }, (_, i) => {
    const start = i / count;
    const len = 1 / count;
    return { index: i, start, length: len, done: Math.min(1, Math.max(0, (frac - start) / len)) };
  });
}
