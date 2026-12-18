import type { ProgressEvent } from "./reducer";

export interface ProgressBuffer {
  push(e: ProgressEvent): void;
  /** Drop pending progress for an id (e.g. it just completed or was removed). */
  discard(id: number): void;
  /** Flush immediately. */
  flush(): void;
  dispose(): void;
}

/**
 * Coalesces progress events: only the newest event per download is kept and the batch is
 * delivered at most once per `intervalMs` (default 250 ms = 4 updates per second).
 */
export function createProgressBuffer(onFlush: (batch: ProgressEvent[]) => void, intervalMs = 250): ProgressBuffer {
  const pending = new Map<number, ProgressEvent>();
  let timer: ReturnType<typeof setTimeout> | null = null;

  const flush = () => {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    if (pending.size === 0) return;
    const batch = [...pending.values()];
    pending.clear();
    onFlush(batch);
  };

  return {
    push(e) {
      pending.set(e.id, e);
      if (!timer) timer = setTimeout(flush, intervalMs);
    },
    discard(id) {
      pending.delete(id);
    },
    flush,
    dispose() {
      if (timer) clearTimeout(timer);
      timer = null;
      pending.clear();
    },
  };
}
