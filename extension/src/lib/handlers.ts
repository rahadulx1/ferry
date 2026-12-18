import { deriveFileName } from "./filename";
import { parseMasterPlaylist, addMediaEntry, detectMedia, type MediaEntry, type Variant } from "./media";
import { buildAddRequest, type BgMessage, type CookieLike } from "./messages";
import { callHost, type HostResult, type SendNative } from "./native";
import { skipReason, type SkipReason } from "./rules";
import type { Settings } from "./settings";

/** Everything the handlers need from the browser. Implemented over chrome.* in background.ts, faked in tests. */
export interface Api {
  sendNative: SendNative;
  getCookies(url: string): Promise<CookieLike[]>;
  cancelDownload(id: number): Promise<void>;
  eraseDownload(id: number): Promise<void>;
  loadSettings(): Promise<Settings>;
  getMedia(tabId: number): Promise<MediaEntry[]>;
  setMedia(tabId: number, list: MediaEntry[]): Promise<void>;
  tabUrl(tabId: number): Promise<string | undefined>;
  fetchText(url: string): Promise<string>;
  notifyTab(tabId: number): void;
  userAgent: string;
  now(): number;
}

export interface BgState {
  altDown: boolean;
  altUpAt: number;
}
export const newState = (): BgState => ({ altDown: false, altUpAt: 0 });

const ALT_GRACE_MS = 1500;

export interface DownloadItemLike {
  id: number;
  url: string;
  finalUrl?: string;
  referrer?: string;
  filename?: string;
  fileSize?: number;
  totalBytes?: number;
}

export type CatchOutcome =
  | { action: "caught"; id: number }
  | { action: "skipped"; reason: SkipReason | "alt-bypass" }
  | { action: "fallback"; error: string };

async function cookiesFor(api: Api, url: string): Promise<CookieLike[]> {
  try {
    return await api.getCookies(url);
  } catch {
    return [];
  }
}

/** Handle `downloads.onCreated`. The browser download is cancelled only after the host replies `added`. */
export async function handleDownloadCreated(api: Api, st: BgState, item: DownloadItemLike): Promise<CatchOutcome> {
  const settings = await api.loadSettings();
  const url = item.finalUrl || item.url;
  const size = item.totalBytes && item.totalBytes > 0 ? item.totalBytes : item.fileSize;
  const reason = skipReason({ url, filename: item.filename, fileSize: size }, settings);
  if (reason) return { action: "skipped", reason };
  if (settings.bypassAlt && (st.altDown || api.now() - st.altUpAt < ALT_GRACE_MS)) {
    return { action: "skipped", reason: "alt-bypass" };
  }
  const req = buildAddRequest({
    url,
    referrer: item.referrer || undefined,
    fileName: deriveFileName({ filename: item.filename, url }),
    cookies: await cookiesFor(api, url),
    userAgent: api.userAgent,
    start: true,
  });
  const res = await callHost(api.sendNative, req);
  if (!res.ok || res.kind !== "added") {
    // Host failed or unreachable: leave the browser download alone.
    return { action: "fallback", error: res.ok ? "unexpected reply" : res.error };
  }
  try {
    await api.cancelDownload(item.id);
    await api.eraseDownload(item.id);
  } catch {
    /* already finished or gone; Ferry has the job either way */
  }
  return { action: "caught", id: res.id };
}

/** Send explicit URLs (context menu) to Ferry. Returns number accepted. */
export async function sendUrls(api: Api, urls: string[], referrer?: string): Promise<{ added: number; failed: number }> {
  let added = 0;
  let failed = 0;
  for (const url of dedupeHttp(urls)) {
    const res = await callHost(
      api.sendNative,
      buildAddRequest({
        url,
        referrer,
        fileName: deriveFileName({ url }),
        cookies: await cookiesFor(api, url),
        userAgent: api.userAgent,
        start: true,
      }),
    );
    if (res.ok && res.kind === "added") added++;
    else failed++;
  }
  return { added, failed };
}

export function dedupeHttp(urls: string[]): string[] {
  const seen = new Set<string>();
  for (const u of urls) {
    try {
      const p = new URL(u);
      if (p.protocol === "http:" || p.protocol === "https:") seen.add(p.toString());
    } catch {
      /* skip */
    }
  }
  return [...seen];
}

export interface MenuClick {
  menuItemId: string;
  linkUrl?: string;
  srcUrl?: string;
  pageUrl?: string;
}
export const MENU_ONE = "ferry-download";
export const MENU_ALL = "ferry-download-all";

/** `collectLinks` runs the page-side script (scripting.executeScript) and returns hrefs. */
export async function handleMenuClick(
  api: Api,
  info: MenuClick,
  collectLinks: () => Promise<string[]>,
): Promise<{ added: number; failed: number }> {
  if (info.menuItemId === MENU_ONE) {
    const u = info.linkUrl || info.srcUrl;
    return u ? sendUrls(api, [u], info.pageUrl) : { added: 0, failed: 0 };
  }
  if (info.menuItemId === MENU_ALL) {
    let links: string[] = [];
    try {
      links = await collectLinks();
    } catch {
      /* page not scriptable */
    }
    return sendUrls(api, links, info.pageUrl);
  }
  return { added: 0, failed: 0 };
}

/** Record a webRequest response if it looks like media. Observe-only. */
export async function handleResponseHeaders(
  api: Api,
  d: { tabId: number; url: string; contentType?: string; contentLength?: number; pageUrl?: string },
): Promise<boolean> {
  if (d.tabId < 0) return false;
  const pageUrl = d.pageUrl ?? (await api.tabUrl(d.tabId));
  const kind = detectMedia({ url: d.url, contentType: d.contentType, contentLength: d.contentLength, pageUrl });
  if (!kind) return false;
  const list = await api.getMedia(d.tabId);
  await api.setMedia(d.tabId, addMediaEntry(list, { url: d.url, kind, contentType: d.contentType, size: d.contentLength, time: api.now() }));
  api.notifyTab(d.tabId);
  return true;
}

export type BgReply =
  | { ok: true }
  | { ok: true; connected: boolean; appVersion?: string; error?: string }
  | { ok: true; media: MediaEntry[] }
  | { ok: true; variants: Variant[]; drm: boolean }
  | { ok: false; error: string };

export async function handleMessage(api: Api, st: BgState, msg: BgMessage, tabId: number | undefined): Promise<BgReply> {
  switch (msg.type) {
    case "alt":
      if (msg.down) st.altDown = true;
      else if (st.altDown) {
        st.altDown = false;
        st.altUpAt = api.now();
      }
      return { ok: true };
    case "ping": {
      const r: HostResult = await callHost(api.sendNative, { cmd: "ping" }, 4000);
      return r.ok && r.kind === "pong"
        ? { ok: true, connected: true, appVersion: r.appVersion }
        : { ok: true, connected: false, error: r.ok ? "unexpected reply" : r.error };
    }
    case "get-media":
      return tabId === undefined ? { ok: true, media: [] } : { ok: true, media: await api.getMedia(tabId) };
    case "get-variants": {
      try {
        const pl = parseMasterPlaylist(await api.fetchText(msg.url), msg.url);
        return { ok: true, variants: pl.drm ? [] : pl.variants, drm: pl.drm };
      } catch (e) {
        return { ok: false, error: e instanceof Error ? e.message : String(e) };
      }
    }
    case "download-media": {
      const referrer = tabId !== undefined ? await api.tabUrl(tabId) : undefined;
      const r = await sendUrls(api, [msg.url], referrer);
      return r.added ? { ok: true } : { ok: false, error: "Ferry did not accept the download" };
    }
  }
}
