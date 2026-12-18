import { normalizeSettings } from "./lib/settings";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

async function main() {
  const box = $<HTMLInputElement>("enabled");
  const s = normalizeSettings((await chrome.storage.local.get("settings")).settings);
  box.checked = s.enabled;
  box.addEventListener("change", async () => {
    const cur = normalizeSettings((await chrome.storage.local.get("settings")).settings);
    await chrome.storage.local.set({ settings: { ...cur, enabled: box.checked } });
  });
  $("open-options").addEventListener("click", (e) => {
    e.preventDefault();
    void chrome.runtime.openOptionsPage();
  });
  const st = $("status");
  const r = await chrome.runtime.sendMessage({ type: "ping" }).catch(() => ({ connected: false, error: "no response" }));
  st.textContent = r.connected ? `Connected to Ferry ${r.appVersion ?? ""}`.trim() : `Ferry not reachable: ${r.error ?? "unknown"}`;
  st.className = "status " + (r.connected ? "ok" : "bad");
}
void main();
