import { newState, type Api } from "../src/lib/handlers";
import { DEFAULT_SETTINGS, type Settings } from "../src/lib/settings";
import type { MediaEntry } from "../src/lib/media";

export interface Fake {
  api: Api;
  sent: unknown[];
  cancelled: number[];
  erased: number[];
  notified: number[];
  media: Map<number, MediaEntry[]>;
  clock: { t: number };
  settings: Settings;
  reply: (req: unknown) => Promise<unknown>;
  tabUrls: Map<number, string>;
  playlists: Map<string, string>;
}

export function makeFake(over: Partial<Settings> = {}): Fake {
  const f: Fake = {
    sent: [],
    cancelled: [],
    erased: [],
    notified: [],
    media: new Map(),
    clock: { t: 10_000 },
    settings: { ...DEFAULT_SETTINGS, ...over },
    reply: async (req) => ((req as { cmd: string }).cmd === "ping" ? { type: "pong", version: 1, app_version: "0.1" } : { type: "added", id: 7 }),
    tabUrls: new Map(),
    playlists: new Map(),
    api: undefined as unknown as Api,
  };
  f.api = {
    sendNative: async (m) => {
      f.sent.push(m);
      return f.reply(m);
    },
    getCookies: async () => [{ name: "sid", value: "abc" }],
    cancelDownload: async (id) => void f.cancelled.push(id),
    eraseDownload: async (id) => void f.erased.push(id),
    loadSettings: async () => f.settings,
    getMedia: async (t) => f.media.get(t) ?? [],
    setMedia: async (t, l) => void f.media.set(t, l),
    tabUrl: async (t) => f.tabUrls.get(t),
    fetchText: async (u) => {
      const p = f.playlists.get(u);
      if (p === undefined) throw new Error("404");
      return p;
    },
    notifyTab: (t) => void f.notified.push(t),
    userAgent: "TestUA/1.0",
    now: () => f.clock.t,
  };
  return f;
}
export { newState };
