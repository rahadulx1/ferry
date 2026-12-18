import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Api, Category, CoreEvent, CoreSettings, Download, Prefs, Queue, UiAction } from "./types";
import { DEFAULT_PREFS } from "./types";

// Row shapes exactly as serialised by the Rust side (snake_case).
interface RowDto {
  id: number;
  url: string;
  referrer: string | null;
  file_name: string;
  save_path: string;
  size: number | null;
  downloaded: number;
  status: Download["status"];
  error: string | null;
  category_id: number | null;
  queue_id: number;
  created_at: number;
  finished_at: number | null;
}
interface QueueDto {
  id: number;
  name: string;
  max_parallel: number;
  schedule: string | null;
  after_finish: string;
}
interface SettingsDto {
  download_dir: string;
  connections: number;
  per_host_cap: number;
  speed_limit: number;
  max_parallel: number;
  proxy: string | null;
  user_agent: string | null;
}

export const fromRow = (r: RowDto): Download => ({
  id: r.id,
  url: r.url,
  referrer: r.referrer,
  fileName: r.file_name,
  savePath: r.save_path,
  size: r.size,
  downloaded: r.downloaded,
  status: r.status,
  error: r.error,
  categoryId: r.category_id,
  queueId: r.queue_id,
  createdAt: r.created_at,
  finishedAt: r.finished_at,
  speedBps: 0,
  lastTry: (r.finished_at ?? r.created_at) * 1000,
  description: "",
});
const fromQueue = (q: QueueDto): Queue => ({
  id: q.id,
  name: q.name,
  maxParallel: q.max_parallel,
  schedule: q.schedule,
  afterFinish: q.after_finish,
});
const toQueue = (q: Queue): QueueDto => ({
  id: q.id,
  name: q.name,
  max_parallel: q.maxParallel,
  schedule: q.schedule,
  after_finish: q.afterFinish,
});
const fromSettings = (s: SettingsDto): CoreSettings => ({
  downloadDir: s.download_dir,
  connections: s.connections,
  perHostCap: s.per_host_cap,
  speedLimit: s.speed_limit,
  maxParallel: s.max_parallel,
  proxy: s.proxy,
  userAgent: s.user_agent,
});

export function createTauriApi(): Api {
  return {
    kind: "tauri",
    async listDownloads() {
      return (await invoke<RowDto[]>("list_downloads")).map(fromRow);
    },
    addDownload: (a) =>
      invoke<number>("add_download", {
        args: { url: a.url, referrer: a.referrer, fileName: a.fileName, dir: a.dir, queueId: a.queueId, start: a.start },
      }),
    pause: (id) => invoke("pause", { id }),
    resume: (id) => invoke("resume", { id }),
    pauseAll: () => invoke("pause_all"),
    remove: (id, deleteFiles) => invoke("remove", { id, deleteFiles }),
    setSpeedLimit: (bps) => invoke("set_speed_limit", { bps }),
    async getSettings() {
      return fromSettings(await invoke<SettingsDto>("get_settings"));
    },
    async setSettings(s) {
      // The Rust struct has more fields (schema); start from the current value and overlay ours.
      const cur = await invoke<SettingsDto>("get_settings");
      await invoke("set_settings", {
        settings: {
          ...cur,
          download_dir: s.downloadDir,
          connections: s.connections,
          per_host_cap: s.perHostCap,
          speed_limit: s.speedLimit,
          max_parallel: s.maxParallel,
          proxy: s.proxy,
          user_agent: s.userAgent,
        },
      });
    },
    listCategories: () => invoke<Category[]>("list_categories"),
    async listQueues() {
      return (await invoke<QueueDto[]>("list_queues")).map(fromQueue);
    },
    updateQueue: (q) => invoke("update_queue", { queue: toQueue(q) }),
    createQueue: (name, maxParallel) => invoke<number>("create_queue", { name, maxParallel }),
    async getPrefs() {
      return { ...DEFAULT_PREFS, ...(await invoke<Partial<Prefs>>("get_prefs")) };
    },
    setPrefs: (prefs) => invoke("set_prefs", { prefs }),
    openPath: (path) => invoke("open_path", { path }),
    async grabberPreview() {
      return []; // the crawler is not implemented in the engine yet
    },
    async onEvent(cb) {
      return listen<CoreEvent>("ferry://event", (e) => cb(e.payload));
    },
    async onUiAction(cb) {
      const a = await listen<string>("ferry://ui", (e) => cb(e.payload as UiAction));
      const b = await listen<string>("ferry://deep-link", (e) => cb({ deepLink: e.payload }));
      return () => {
        a();
        b();
      };
    },
  };
}
