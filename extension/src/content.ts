import type { MediaEntry, Variant } from "./lib/media";

type Reply = { ok: boolean; media?: MediaEntry[]; variants?: Variant[]; drm?: boolean; error?: string };
const send = (m: unknown): Promise<Reply> => chrome.runtime.sendMessage(m).catch(() => ({ ok: false }));

// --- Alt tracking: lets the background skip catching a download when Alt is held.
let altSent = false;
const setAlt = (down: boolean) => {
  if (down === altSent) return;
  altSent = down;
  void send({ type: "alt", down });
};
addEventListener("keydown", (e) => setAlt(e.altKey), true);
addEventListener("keyup", (e) => setAlt(e.altKey), true);
addEventListener("mousedown", (e) => setAlt(e.altKey), true);
addEventListener("click", (e) => setAlt(e.altKey), true);
addEventListener("blur", () => setAlt(false));

// --- Floating "Download this video" button.
let host: HTMLElement | null = null;
let panel: HTMLElement | null = null;

function ensureUi(): HTMLElement {
  if (host) return host;
  host = document.createElement("div");
  host.style.cssText = "position:fixed;top:12px;right:12px;z-index:2147483647;font:13px system-ui,sans-serif;";
  const root = host.attachShadow({ mode: "closed" });
  const btn = document.createElement("button");
  btn.textContent = "Download this video";
  btn.style.cssText = "background:#0b5fff;color:#fff;border:0;border-radius:6px;padding:8px 12px;cursor:pointer;box-shadow:0 2px 8px rgba(0,0,0,.4)";
  panel = document.createElement("div");
  panel.style.cssText = "display:none;margin-top:6px;background:#222;color:#fff;border-radius:6px;padding:6px;max-width:280px;box-shadow:0 2px 8px rgba(0,0,0,.4)";
  btn.addEventListener("click", () => void openPanel());
  root.append(btn, panel);
  document.documentElement.append(host);
  return host;
}

function row(label: string, onClick: () => void): HTMLElement {
  const b = document.createElement("button");
  b.textContent = label;
  b.style.cssText = "display:block;width:100%;text-align:left;background:none;color:inherit;border:0;padding:6px;cursor:pointer;overflow:hidden;text-overflow:ellipsis;white-space:nowrap";
  b.addEventListener("click", () => {
    onClick();
    if (panel) panel.style.display = "none";
  });
  return b;
}

async function openPanel() {
  if (!panel) return;
  if (panel.style.display === "block") {
    panel.style.display = "none";
    return;
  }
  const { media = [] } = await send({ type: "get-media" });
  panel.replaceChildren();
  for (const m of media) {
    if (m.kind === "hls") {
      const v = await send({ type: "get-variants", url: m.url });
      if (v.drm) continue;
      if (v.variants && v.variants.length) {
        for (const q of v.variants) panel.append(row(`HLS ${q.label}`, () => void send({ type: "download-media", url: q.url })));
        continue;
      }
    }
    const name = m.url.split("?")[0]!.split("/").pop() || m.url;
    panel.append(row(`${m.kind.toUpperCase()} ${name}`, () => void send({ type: "download-media", url: m.url })));
  }
  if (!panel.childElementCount) panel.textContent = "No downloadable video found.";
  panel.style.display = "block";
}

async function refresh() {
  const { media = [] } = await send({ type: "get-media" });
  if (media.length) ensureUi();
  else if (host) {
    host.remove();
    host = null;
    panel = null;
  }
}

chrome.runtime.onMessage.addListener((m) => {
  if (m && m.type === "media-updated") void refresh();
});
void refresh();
