export type Status = "queued" | "downloading" | "paused" | "completed" | "failed";

/** A download as the UI sees it (camelCase; live fields are filled from events). */
export interface Download {
  id: number;
  url: string;
  referrer: string | null;
  fileName: string;
  savePath: string;
  size: number | null;
  downloaded: number;
  status: Status;
  error: string | null;
  categoryId: number | null;
  queueId: number;
  createdAt: number; // epoch seconds
  finishedAt: number | null;
  speedBps: number; // live, 0 when idle
  /** Live: open connections; 0 while waiting for a free slot on a busy server. */
  connections?: number;
  lastTry: number; // epoch ms of the last status/progress change
  description: string;
}

export interface Category {
  id: number;
  name: string;
  /** Space separated lowercase extensions without dots. */
  extensions: string;
  folder: string;
}

export interface Queue {
  id: number;
  name: string;
  maxParallel: number;
  /** JSON, see lib/schedule.ts */
  schedule: string | null;
  afterFinish: string;
}

/** Mirrors ferry_core::Settings. */
export interface CoreSettings {
  downloadDir: string;
  connections: number;
  perHostCap: number;
  speedLimit: number; // bytes/sec, 0 = unlimited
  maxParallel: number;
  proxy: string | null;
  userAgent: string | null;
}

/** Columns of the download list, in display order. */
export const ALL_COLUMNS = [
  "fileName", "size", "downloaded", "status", "timeLeft", "speed", "connections",
  "added", "finished", "lastTry", "saveTo", "url", "description",
] as const;
export type ColumnId = (typeof ALL_COLUMNS)[number];
export const DEFAULT_COLUMNS: ColumnId[] = ["fileName", "size", "status", "timeLeft", "speed", "added", "description"];

export interface SortState {
  key: ColumnId;
  dir: "asc" | "desc";
}
/** Newest first by start time. */
export const DEFAULT_SORT: SortState = { key: "added", dir: "desc" };

export interface SiteLogin {
  host: string;
  username: string;
}

/** UI-only preferences, persisted as a JSON blob next to the database. */
export interface Prefs {
  theme: "system" | "light" | "dark";
  language: "en" | "bn";
  showCompleteDialog: boolean;
  closeToTray: boolean;
  startWithSystem: boolean;
  soundOnComplete: boolean;
  soundOnError: boolean;
  proxyMode: "system" | "none" | "manual";
  integrationEnabled: boolean;
  integrationOverrideKey: "none" | "alt" | "ctrl" | "shift";
  minFileSizeKb: number;
  siteLogins: SiteLogin[];
  /** Per-category folder overrides, keyed by category id. */
  saveTo: Record<string, string>;
  /** Extra extensions per category id (File types tab). */
  extraExtensions: Record<string, string>;
  /** Descriptions are not stored by the engine yet; kept here by download id. */
  descriptions: Record<string, string>;
  /** Visible list columns (file name is always shown). */
  columns: ColumnId[];
  /** Column widths in px, by column id. */
  columnWidths: Record<string, number>;
  sort: SortState;
}

export const DEFAULT_PREFS: Prefs = {
  theme: "system",
  language: "en",
  showCompleteDialog: true,
  closeToTray: true,
  startWithSystem: false,
  soundOnComplete: true,
  soundOnError: true,
  proxyMode: "system",
  integrationEnabled: true,
  integrationOverrideKey: "alt",
  minFileSizeKb: 0,
  siteLogins: [],
  saveTo: {},
  extraExtensions: {},
  descriptions: {},
  columns: DEFAULT_COLUMNS,
  columnWidths: {},
  sort: DEFAULT_SORT,
};

export interface AddArgs {
  url: string;
  referrer?: string;
  fileName?: string;
  dir?: string;
  queueId?: number;
  /** false = "Download later": add paused in the queue. */
  start?: boolean;
  description?: string;
}

/** Engine events (ferry_core::Event, tag "type"). */
export type CoreEvent =
  | { type: "added"; id: number }
  | { type: "status"; id: number; status: Status; error: string | null }
  | { type: "progress"; id: number; downloaded: number; total: number | null; speed_bps: number; connections?: number }
  | { type: "removed"; id: number }
  | { type: "queue_finished"; queue_id: number; after_finish: string };

export type UiAction = "add-url" | "limiter-on" | "limiter-off" | { deepLink: string };

export interface GrabberOptions {
  startUrl: string;
  extensions: string;
  depth: number;
  sameDomain: boolean;
}
export interface GrabbedFile {
  url: string;
  fileName: string;
  size: number | null;
}

export interface Api {
  readonly kind: "tauri" | "mock";
  listDownloads(): Promise<Download[]>;
  addDownload(args: AddArgs): Promise<number>;
  pause(id: number): Promise<void>;
  resume(id: number): Promise<void>;
  pauseAll(): Promise<void>;
  remove(id: number, deleteFiles: boolean): Promise<void>;
  setSpeedLimit(bps: number): Promise<void>;
  getSettings(): Promise<CoreSettings>;
  setSettings(s: CoreSettings): Promise<void>;
  listCategories(): Promise<Category[]>;
  listQueues(): Promise<Queue[]>;
  updateQueue(q: Queue): Promise<void>;
  createQueue(name: string, maxParallel: number): Promise<number>;
  getPrefs(): Promise<Prefs>;
  setPrefs(p: Prefs): Promise<void>;
  openPath(path: string): Promise<void>;
  grabberPreview(o: GrabberOptions): Promise<GrabbedFile[]>;
  /** Subscribe to engine events; resolves to an unsubscribe function. */
  onEvent(cb: (e: CoreEvent) => void): Promise<() => void>;
  /** Tray menu and deep-link actions. */
  onUiAction(cb: (a: UiAction) => void): Promise<() => void>;
}
