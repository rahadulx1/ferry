import { create } from "zustand";
import { getApi } from "../api";
import type { Category, CoreEvent, Download, Prefs, Queue, CoreSettings } from "../api/types";
import { ALL_COLUMNS, DEFAULT_COLUMNS, DEFAULT_PREFS, DEFAULT_SORT, type ColumnId } from "../api/types";
import { useUi } from "./ui";
import { applyEvent, applyProgress, toMap, type DownloadMap } from "./reducer";
import { createProgressBuffer, type ProgressBuffer } from "./throttle";

interface DownloadsState {
  items: DownloadMap;
  categories: Category[];
  queues: Queue[];
  settings: CoreSettings | null;
  prefs: Prefs;
  loaded: boolean;
  limiterOn: boolean;
  load(): Promise<void>;
  /** Wire engine events into the store; returns a disposer. */
  connect(): Promise<() => void>;
  handleEvent(e: CoreEvent): void;
  setPrefs(p: Prefs): Promise<void>;
  setSettings(s: CoreSettings): Promise<void>;
  setQueues(q: Queue[]): void;
  setLimiter(on: boolean): void;
}

let buffer: ProgressBuffer | null = null;
/** Listeners for completed downloads (used to open the complete dialog). */
const completedSubs = new Set<(id: number) => void>();
export const onCompleted = (cb: (id: number) => void) => {
  completedSubs.add(cb);
  return () => {
    completedSubs.delete(cb);
  };
};

export const useDownloads = create<DownloadsState>((set, get) => {
  const getBuffer = () =>
    (buffer ??= createProgressBuffer((batch) => set((s) => ({ items: applyProgress(s.items, batch, Date.now()) }))));

  return {
    items: {},
    categories: [],
    queues: [],
    settings: null,
    prefs: DEFAULT_PREFS,
    loaded: false,
    limiterOn: false,

    async load() {
      const api = getApi();
      const [list, categories, queues, settings, raw] = await Promise.all([
        api.listDownloads(), api.listCategories(), api.listQueues(), api.getSettings(), api.getPrefs(),
      ]);
      const prefs = normalizePrefs(raw);
      useUi.getState().setSort(prefs.sort);
      const descriptions = prefs.descriptions;
      const withDesc = list.map((d) => ({ ...d, description: descriptions[String(d.id)] ?? d.description }));
      set({ items: toMap(withDesc), categories, queues, settings, prefs, loaded: true, limiterOn: settings.speedLimit > 0 });
    },

    async connect() {
      const off = await getApi().onEvent((e) => get().handleEvent(e));
      return () => {
        off();
        buffer?.dispose();
        buffer = null;
      };
    },

    handleEvent(e) {
      if (e.type === "progress") {
        getBuffer().push(e);
        return;
      }
      if (e.type === "added") {
        void getApi().listDownloads().then((list) => {
          const row = list.find((d) => d.id === e.id);
          if (!row) return;
          const desc = get().prefs.descriptions[String(row.id)] ?? "";
          set((s) => ({ items: { ...s.items, [row.id]: s.items[row.id] ?? { ...row, description: desc } } }));
        });
        return;
      }
      if (e.type === "queue_finished") return;
      // A terminal status must not be overwritten by an older buffered progress sample.
      if (e.type === "removed" || (e.type === "status" && e.status !== "downloading")) getBuffer().discard(e.id);
      const wasDone = e.type === "status" && e.status === "completed" && get().items[e.id]?.status !== "completed";
      set((s) => ({ items: applyEvent(s.items, e, Date.now()) }));
      if (wasDone) completedSubs.forEach((cb) => cb(e.id));
    },

    async setPrefs(p) {
      set({ prefs: p });
      await getApi().setPrefs(p);
    },
    async setSettings(s) {
      set({ settings: s, limiterOn: s.speedLimit > 0 });
      await getApi().setSettings(s);
      await getApi().setSpeedLimit(s.speedLimit);
    },
    setQueues: (queues) => set({ queues }),
    setLimiter: (limiterOn) => set({ limiterOn }),
  };
});

export const selectList = (s: { items: DownloadMap }): Download[] => Object.values(s.items);

const isColumn = (c: unknown): c is ColumnId => typeof c === "string" && (ALL_COLUMNS as readonly string[]).includes(c);

/** Fill in fields older saved prefs lack and drop anything unknown, so the list always renders. */
export function normalizePrefs(p: Partial<Prefs>): Prefs {
  const merged: Prefs = { ...DEFAULT_PREFS, ...p };
  const cols = Array.isArray(p.columns) ? p.columns.filter(isColumn) : DEFAULT_COLUMNS;
  merged.columns = cols.includes("fileName") ? cols : ["fileName", ...cols];
  merged.sort = p.sort && isColumn(p.sort.key) && (p.sort.dir === "asc" || p.sort.dir === "desc") ? p.sort : DEFAULT_SORT;
  merged.columnWidths = p.columnWidths && typeof p.columnWidths === "object" ? p.columnWidths : {};
  return merged;
}
