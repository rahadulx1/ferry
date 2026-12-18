import { normalizeSettings, parseLines } from "./lib/settings";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

async function main() {
  const s = normalizeSettings((await chrome.storage.local.get("settings")).settings);
  $<HTMLInputElement>("enabled").checked = s.enabled;
  $<HTMLInputElement>("bypassAlt").checked = s.bypassAlt;
  $<HTMLTextAreaElement>("skipExtensions").value = s.skipExtensions.join("\n");
  $<HTMLTextAreaElement>("skipSites").value = s.skipSites.join("\n");
  $<HTMLInputElement>("minSizeKb").value = String(Math.round(s.minSizeBytes / 1024));

  $("save").addEventListener("click", async () => {
    const settings = normalizeSettings({
      enabled: $<HTMLInputElement>("enabled").checked,
      bypassAlt: $<HTMLInputElement>("bypassAlt").checked,
      skipExtensions: parseLines($<HTMLTextAreaElement>("skipExtensions").value),
      skipSites: parseLines($<HTMLTextAreaElement>("skipSites").value),
      minSizeBytes: (Number($<HTMLInputElement>("minSizeKb").value) || 0) * 1024,
    });
    await chrome.storage.local.set({ settings });
    $("saved").textContent = "Saved";
  });

  const st = $("status");
  const r = await chrome.runtime.sendMessage({ type: "ping" }).catch(() => ({ connected: false, error: "no response" }));
  st.textContent = r.connected ? `Connected to Ferry ${r.appVersion ?? ""}`.trim() : `Ferry not reachable: ${r.error ?? "unknown"}`;
  st.className = "status " + (r.connected ? "ok" : "bad");
}
void main();
