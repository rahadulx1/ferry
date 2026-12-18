import { describe, expect, it } from "vitest";
import { handleDownloadCreated, handleMenuClick, handleMessage, handleResponseHeaders, MENU_ALL, MENU_ONE, newState } from "../src/lib/handlers";
import type { Settings } from "../src/lib/settings";
import { makeFake } from "./fakes";

const item = { id: 5, url: "https://files.example.com/a/b/setup.zip", referrer: "https://example.com/dl", filename: "/home/u/Downloads/setup.zip", totalBytes: 5_000_000 };

describe("download catching", () => {
  it("sends add then cancels and erases the browser download", async () => {
    const f = makeFake();
    const out = await handleDownloadCreated(f.api, newState(), item);
    expect(out).toEqual({ action: "caught", id: 7 });
    expect(f.sent).toEqual([
      { cmd: "add", url: item.url, start: true, referrer: "https://example.com/dl", file_name: "setup.zip", cookies: "sid=abc", user_agent: "TestUA/1.0" },
    ]);
    expect(f.cancelled).toEqual([5]);
    expect(f.erased).toEqual([5]);
  });

  it("does NOT cancel when the host replies with an error", async () => {
    const f = makeFake();
    f.reply = async () => ({ type: "error", message: "boom" });
    const out = await handleDownloadCreated(f.api, newState(), item);
    expect(out.action).toBe("fallback");
    expect(f.cancelled).toEqual([]);
    expect(f.erased).toEqual([]);
  });

  it("does NOT cancel when the host is unreachable", async () => {
    const f = makeFake();
    f.api.sendNative = async () => {
      throw new Error("Specified native messaging host not found");
    };
    const out = await handleDownloadCreated(f.api, newState(), item);
    expect(out).toMatchObject({ action: "fallback" });
    expect(f.cancelled).toEqual([]);
  });

  it("does NOT cancel on an unexpected reply type", async () => {
    const f = makeFake();
    f.reply = async () => ({ type: "ok" });
    expect((await handleDownloadCreated(f.api, newState(), item)).action).toBe("fallback");
    expect(f.cancelled).toEqual([]);
  });

  it("still catches when cookies lookup fails", async () => {
    const f = makeFake();
    f.api.getCookies = async () => {
      throw new Error("no");
    };
    expect((await handleDownloadCreated(f.api, newState(), item)).action).toBe("caught");
    expect((f.sent[0] as Record<string, unknown>).cookies).toBeUndefined();
  });

  it("bypasses while Alt is held and shortly after release", async () => {
    const f = makeFake();
    const st = newState();
    await handleMessage(f.api, st, { type: "alt", down: true }, 1);
    expect(await handleDownloadCreated(f.api, st, item)).toEqual({ action: "skipped", reason: "alt-bypass" });
    await handleMessage(f.api, st, { type: "alt", down: false }, 1);
    f.clock.t += 500;
    expect((await handleDownloadCreated(f.api, st, item)).action).toBe("skipped");
    f.clock.t += 5000;
    expect((await handleDownloadCreated(f.api, st, item)).action).toBe("caught");
    expect(f.sent.length).toBe(1);
  });

  it("ignores Alt when bypassAlt is off", async () => {
    const f = makeFake({ bypassAlt: false });
    const st = newState();
    await handleMessage(f.api, st, { type: "alt", down: true }, 1);
    expect((await handleDownloadCreated(f.api, st, item)).action).toBe("caught");
  });

  it("honours skip rules and the global switch without contacting the host", async () => {
    for (const [over, reason] of [
      [{ enabled: false }, "disabled"],
      [{ skipExtensions: ["zip"] }, "extension"],
      [{ skipSites: ["example.com"] }, "site"],
      [{ minSizeBytes: 10_000_000 }, "too-small"],
    ] as [Partial<Settings>, string][]) {
      const f = makeFake(over);
      expect(await handleDownloadCreated(f.api, newState(), item)).toEqual({ action: "skipped", reason });
      expect(f.sent).toEqual([]);
      expect(f.cancelled).toEqual([]);
    }
  });

  it("leaves blob: and data: downloads to the browser", async () => {
    const f = makeFake();
    expect((await handleDownloadCreated(f.api, newState(), { id: 1, url: "blob:https://x/uuid" })).action).toBe("skipped");
  });
});

describe("context menu", () => {
  it("sends a single link", async () => {
    const f = makeFake();
    const r = await handleMenuClick(f.api, { menuItemId: MENU_ONE, linkUrl: "https://x.com/f.iso", pageUrl: "https://x.com/" }, async () => []);
    expect(r).toEqual({ added: 1, failed: 0 });
    expect(f.sent[0]).toMatchObject({ cmd: "add", url: "https://x.com/f.iso", referrer: "https://x.com/", file_name: "f.iso" });
  });
  it("sends all page links, deduped, http(s) only", async () => {
    const f = makeFake();
    const r = await handleMenuClick(f.api, { menuItemId: MENU_ALL, pageUrl: "https://x.com/" }, async () => [
      "https://x.com/a",
      "https://x.com/a",
      "javascript:void(0)",
      "mailto:a@b.c",
      "https://x.com/b",
    ]);
    expect(r).toEqual({ added: 2, failed: 0 });
  });
  it("survives a failing link collector", async () => {
    const f = makeFake();
    const r = await handleMenuClick(f.api, { menuItemId: MENU_ALL }, async () => {
      throw new Error("cannot script");
    });
    expect(r).toEqual({ added: 0, failed: 0 });
  });
});

describe("video grabber handlers", () => {
  it("records media per tab and notifies, ignores YouTube", async () => {
    const f = makeFake();
    f.tabUrls.set(3, "https://site.example/watch");
    expect(await handleResponseHeaders(f.api, { tabId: 3, url: "https://cdn.example/v/master.m3u8" })).toBe(true);
    expect(f.media.get(3)).toHaveLength(1);
    expect(f.notified).toEqual([3]);
    f.tabUrls.set(4, "https://www.youtube.com/watch?v=x");
    expect(await handleResponseHeaders(f.api, { tabId: 4, url: "https://cdn.example/a.m3u8" })).toBe(false);
    expect(await handleResponseHeaders(f.api, { tabId: 5, url: "https://rr1.googlevideo.com/videoplayback", contentType: "video/mp4" })).toBe(false);
    expect(await handleResponseHeaders(f.api, { tabId: -1, url: "https://a/b.m3u8" })).toBe(false);
  });

  it("returns variants and hides DRM playlists", async () => {
    const f = makeFake();
    f.playlists.set("https://c/m.m3u8", "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION=640x360\nlo.m3u8\n");
    f.playlists.set("https://c/d.m3u8", '#EXTM3U\n#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,KEYFORMAT="com.apple.streamingkeydelivery",URI="skd://x"\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv.m3u8\n');
    const a = await handleMessage(f.api, newState(), { type: "get-variants", url: "https://c/m.m3u8" }, 1);
    expect(a).toMatchObject({ ok: true, drm: false, variants: [{ url: "https://c/lo.m3u8", label: "360p" }] });
    const b = await handleMessage(f.api, newState(), { type: "get-variants", url: "https://c/d.m3u8" }, 1);
    expect(b).toMatchObject({ ok: true, drm: true, variants: [] });
  });

  it("download-media sends the tab URL as referrer", async () => {
    const f = makeFake();
    f.tabUrls.set(9, "https://site.example/p");
    expect(await handleMessage(f.api, newState(), { type: "download-media", url: "https://c/v.mp4" }, 9)).toEqual({ ok: true });
    expect(f.sent[0]).toMatchObject({ referrer: "https://site.example/p" });
  });
});

describe("ping", () => {
  it("reports connected and not connected", async () => {
    const f = makeFake();
    expect(await handleMessage(f.api, newState(), { type: "ping" }, undefined)).toMatchObject({ connected: true, appVersion: "0.1" });
    f.reply = async () => {
      throw new Error("nope");
    };
    expect(await handleMessage(f.api, newState(), { type: "ping" }, undefined)).toMatchObject({ connected: false, error: "nope" });
  });
});
