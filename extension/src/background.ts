import { newState, handleDownloadCreated, handleMenuClick, handleMessage, handleResponseHeaders, MENU_ALL, MENU_ONE, type Api } from "./lib/handlers";
import type { BgMessage } from "./lib/messages";
import type { MediaEntry } from "./lib/media";
import { HOST_NAME } from "./lib/native";
import { normalizeSettings } from "./lib/settings";

const state = newState();

const api: Api = {
  sendNative: (msg) => chrome.runtime.sendNativeMessage(HOST_NAME, msg),
  getCookies: async (url) => (await chrome.cookies.getAll({ url })).map((c) => ({ name: c.name, value: c.value })),
  cancelDownload: (id) => chrome.downloads.cancel(id),
  eraseDownload: async (id) => {
    await chrome.downloads.erase({ id });
  },
  loadSettings: async () => normalizeSettings((await chrome.storage.local.get("settings")).settings),
  getMedia: async (tabId) => ((await chrome.storage.session.get(`media:${tabId}`))[`media:${tabId}`] as MediaEntry[] | undefined) ?? [],
  setMedia: (tabId, list) => chrome.storage.session.set({ [`media:${tabId}`]: list }),
  tabUrl: async (tabId) => {
    try {
      return (await chrome.tabs.get(tabId)).url;
    } catch {
      return undefined;
    }
  },
  fetchText: async (url) => {
    const r = await fetch(url);
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    return r.text();
  },
  notifyTab: (tabId) => {
    chrome.tabs.sendMessage(tabId, { type: "media-updated" }).catch(() => {});
  },
  userAgent: navigator.userAgent,
  now: () => Date.now(),
};

chrome.downloads.onCreated.addListener((item) => {
  void handleDownloadCreated(api, state, item);
});

chrome.runtime.onMessage.addListener((msg: BgMessage, sender, sendResponse) => {
  handleMessage(api, state, msg, sender.tab?.id).then(sendResponse, (e) => sendResponse({ ok: false, error: String(e) }));
  return true;
});

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({ id: MENU_ONE, title: "Download with Ferry", contexts: ["link", "image", "video", "audio"] });
    chrome.contextMenus.create({ id: MENU_ALL, title: "Download all links with Ferry", contexts: ["page", "link"] });
  });
});

chrome.contextMenus.onClicked.addListener((info, tab) => {
  const collect = async (): Promise<string[]> => {
    if (tab?.id === undefined) return [];
    const res = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: () => Array.from(document.querySelectorAll("a[href]"), (a) => (a as HTMLAnchorElement).href),
    });
    return (res[0]?.result as string[] | undefined) ?? [];
  };
  void handleMenuClick(api, { menuItemId: String(info.menuItemId), linkUrl: info.linkUrl, srcUrl: info.srcUrl, pageUrl: info.pageUrl }, collect);
});

// Observe only: no blocking, MV3-safe.
chrome.webRequest.onHeadersReceived.addListener(
  (d) => {
    const h = (n: string) => d.responseHeaders?.find((x) => x.name.toLowerCase() === n)?.value;
    const len = Number(h("content-length"));
    const det = d as typeof d & { documentUrl?: string };
    void handleResponseHeaders(api, {
      tabId: d.tabId,
      url: d.url,
      contentType: h("content-type"),
      contentLength: Number.isFinite(len) ? len : undefined,
      pageUrl: det.initiator ?? det.documentUrl,
    });
  },
  { urls: ["<all_urls>"], types: ["media", "xmlhttprequest", "other"] },
  ["responseHeaders"],
);

chrome.tabs.onRemoved.addListener((tabId) => {
  void chrome.storage.session.remove(`media:${tabId}`);
});
chrome.tabs.onUpdated.addListener((tabId, change) => {
  if (change.status === "loading" && change.url === undefined) void chrome.storage.session.remove(`media:${tabId}`);
});
