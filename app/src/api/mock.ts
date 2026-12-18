import type {
  AddArgs, Api, Category, CoreEvent, CoreSettings, Download, GrabbedFile, Prefs, Queue, UiAction,
} from "./types";
import { DEFAULT_PREFS } from "./types";

export interface MockOptions {
  /** Emit simulated progress every 250 ms. Tests turn this off and call `tick()`. */
  autoTick?: boolean;
  seed?: Download[];
}
export interface MockApi extends Api {
  tick(): void;
  emitUi(a: UiAction): void;
}

const MB = 1024 * 1024;
const now = () => Date.now();

const CATEGORIES: Category[] = [
  { id: 1, name: "Compressed", extensions: "zip rar 7z gz tgz tar bz2 xz zst iso", folder: "~/Downloads/Compressed" },
  { id: 2, name: "Documents", extensions: "pdf doc docx xls xlsx ppt pptx txt rtf odt epub csv", folder: "~/Downloads/Documents" },
  { id: 3, name: "Music", extensions: "mp3 flac wav aac m4a ogg opus wma", folder: "~/Downloads/Music" },
  { id: 4, name: "Programs", extensions: "exe msi dmg pkg deb rpm appimage apk", folder: "~/Downloads/Programs" },
  { id: 5, name: "Video", extensions: "mp4 mkv avi mov webm flv wmv m4v ts", folder: "~/Downloads/Video" },
];

function seedDownloads(): Download[] {
  const mk = (id: number, name: string, size: number | null, done: number, status: Download["status"], queueId = 1): Download => ({
    id,
    url: `https://example.com/files/${name}`,
    referrer: null,
    fileName: name,
    savePath: `~/Downloads/${name}`,
    size,
    downloaded: done,
    status,
    error: status === "failed" ? "connection reset" : null,
    categoryId: null,
    queueId,
    createdAt: Math.floor(now() / 1000) - id * 3600,
    finishedAt: status === "completed" ? Math.floor(now() / 1000) - id * 1800 : null,
    speedBps: 0,
    lastTry: now() - id * 3600_000,
    description: "",
  });
  return [
    mk(1, "ubuntu-24.04-desktop-amd64.iso", 5800 * MB, 2100 * MB, "downloading"),
    mk(2, "ferry-setup-1.0.0.exe", 82 * MB, 82 * MB, "completed"),
    mk(3, "annual-report.pdf", 12 * MB, 3 * MB, "paused"),
    mk(4, "holiday-clip.mp4", 640 * MB, 120 * MB, "downloading"),
    mk(5, "album-flac.zip", 410 * MB, 0, "queued", 2),
    mk(6, "broken-link.7z", null, 0, "failed"),
    mk(7, "podcast-ep-42.mp3", 48 * MB, 48 * MB, "completed"),
    mk(8, "dataset.csv", 230 * MB, 90 * MB, "paused", 2),
  ];
}

export function createMockApi(opts: MockOptions = {}): MockApi {
  let items = new Map<number, Download>((opts.seed ?? seedDownloads()).map((d) => [d.id, { ...d }]));
  let nextId = Math.max(0, ...items.keys()) + 1;
  let settings: CoreSettings = {
    downloadDir: "~/Downloads",
    connections: 8,
    perHostCap: 8,
    speedLimit: 0,
    maxParallel: 4,
    proxy: null,
    userAgent: null,
  };
  let prefs: Prefs = { ...DEFAULT_PREFS };
  let queues: Queue[] = [
    { id: 1, name: "Main queue", maxParallel: 4, schedule: null, afterFinish: "none" },
    { id: 2, name: "Night queue", maxParallel: 2, schedule: null, afterFinish: "none" },
  ];
  const listeners = new Set<(e: CoreEvent) => void>();
  const uiListeners = new Set<(a: UiAction) => void>();
  const emit = (e: CoreEvent) => listeners.forEach((l) => l(e));

  const setStatus = (d: Download, status: Download["status"], error: string | null = null) => {
    d.status = status;
    d.error = error;
    d.lastTry = now();
    if (status !== "downloading") d.speedBps = 0;
    emit({ type: "status", id: d.id, status, error });
  };

  function tick() {
    for (const d of items.values()) {
      if (d.status !== "downloading") continue;
      const rate = settings.speedLimit > 0 ? settings.speedLimit : (2 + (d.id % 5)) * MB;
      const step = Math.round(rate / 4);
      const total = d.size ?? 100 * MB;
      d.downloaded = Math.min(total, d.downloaded + step);
      d.speedBps = rate;
      d.lastTry = now();
      emit({ type: "progress", id: d.id, downloaded: d.downloaded, total: d.size, speed_bps: rate });
      if (d.downloaded >= total) {
        d.finishedAt = Math.floor(now() / 1000);
        setStatus(d, "completed");
      }
    }
  }
  const timer = opts.autoTick ? setInterval(tick, 250) : null;
  (timer as unknown as { unref?: () => void } | null)?.unref?.();

  const get = (id: number) => {
    const d = items.get(id);
    if (!d) throw new Error(`no download ${id}`);
    return d;
  };

  return {
    kind: "mock",
    tick,
    emitUi: (a) => uiListeners.forEach((l) => l(a)),
    async listDownloads() {
      return [...items.values()].map((d) => ({ ...d }));
    },
    async addDownload(a: AddArgs) {
      const id = nextId++;
      const name = decodeURIComponent(a.fileName || a.url.split("?")[0].split("/").filter(Boolean).pop() || "download");
      const d: Download = {
        id, url: a.url, referrer: a.referrer ?? null, fileName: name,
        savePath: `${a.dir ?? settings.downloadDir}/${name}`,
        size: 20 * MB + id * MB, downloaded: 0, status: "queued", error: null, categoryId: null,
        queueId: a.queueId ?? 1, createdAt: Math.floor(now() / 1000), finishedAt: null, speedBps: 0,
        lastTry: now(), description: a.description ?? "",
      };
      items.set(id, d);
      emit({ type: "added", id });
      setStatus(d, a.start === false ? "paused" : "downloading");
      return id;
    },
    async pause(id) {
      const d = get(id);
      if (d.status === "downloading" || d.status === "queued") setStatus(d, "paused");
    },
    async resume(id) {
      const d = get(id);
      if (d.status === "paused" || d.status === "failed" || d.status === "queued") setStatus(d, "downloading");
    },
    async pauseAll() {
      for (const d of items.values()) if (d.status === "downloading" || d.status === "queued") setStatus(d, "paused");
    },
    async remove(id) {
      items.delete(id);
      emit({ type: "removed", id });
    },
    async setSpeedLimit(bps) {
      settings = { ...settings, speedLimit: bps };
    },
    async getSettings() {
      return { ...settings };
    },
    async setSettings(s) {
      settings = { ...s };
    },
    async listCategories() {
      return CATEGORIES.map((c) => ({ ...c }));
    },
    async listQueues() {
      return queues.map((q) => ({ ...q }));
    },
    async updateQueue(q) {
      queues = queues.map((x) => (x.id === q.id ? { ...q } : x));
    },
    async createQueue(name, maxParallel) {
      const id = Math.max(0, ...queues.map((q) => q.id)) + 1;
      queues = [...queues, { id, name, maxParallel, schedule: null, afterFinish: "none" }];
      return id;
    },
    async getPrefs() {
      return JSON.parse(JSON.stringify(prefs)) as Prefs;
    },
    async setPrefs(p) {
      prefs = JSON.parse(JSON.stringify(p)) as Prefs;
    },
    async openPath() {},
    async grabberPreview(o): Promise<GrabbedFile[]> {
      const exts = o.extensions.split(/[\s,]+/).filter(Boolean);
      const base = o.startUrl.replace(/\/+$/, "");
      return exts.slice(0, 4).flatMap((e, i) =>
        [1, 2].map((n) => ({ url: `${base}/sample-${i}${n}.${e}`, fileName: `sample-${i}${n}.${e}`, size: (i + n) * MB })),
      );
    },
    async onEvent(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    async onUiAction(cb) {
      uiListeners.add(cb);
      return () => uiListeners.delete(cb);
    },
  };
}
