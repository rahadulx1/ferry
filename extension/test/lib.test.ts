import { describe, expect, it } from "vitest";
import { deriveFileName } from "../src/lib/filename";
import { addMediaEntry, detectMedia, parseMasterPlaylist } from "../src/lib/media";
import { buildAddRequest } from "../src/lib/messages";
import { callHost, parseResponse } from "../src/lib/native";
import { extensionOf, hostMatches, skipReason } from "../src/lib/rules";
import { DEFAULT_SETTINGS, normalizeSettings, parseLines } from "../src/lib/settings";

describe("rules", () => {
  it("matches hosts incl. subdomains and wildcard", () => {
    expect(hostMatches("a.example.com", "example.com")).toBe(true);
    expect(hostMatches("example.com", "*.example.com")).toBe(true);
    expect(hostMatches("notexample.com", "example.com")).toBe(false);
  });
  it("extracts extensions", () => {
    expect(extensionOf("/tmp/Foo.TAR.GZ")).toBe("gz");
    expect(extensionOf("https://x/y/file.Torrent?a=1")).toBe("torrent");
    expect(extensionOf("C:\\dl\\noext")).toBe("");
  });
  it("checks extension from URL when filename is empty", () => {
    const s = { ...DEFAULT_SETTINGS, skipExtensions: ["torrent"] };
    expect(skipReason({ url: "https://x/a.torrent" }, s)).toBe("extension");
    expect(skipReason({ url: "https://x/a.zip" }, s)).toBeNull();
  });
  it("min size only applies to known sizes", () => {
    const s = { ...DEFAULT_SETTINGS, minSizeBytes: 1000 };
    expect(skipReason({ url: "https://x/a", fileSize: 10 }, s)).toBe("too-small");
    expect(skipReason({ url: "https://x/a", fileSize: -1 }, s)).toBeNull();
    expect(skipReason({ url: "https://x/a" }, s)).toBeNull();
  });
});

describe("settings", () => {
  it("normalizes junk", () => {
    expect(normalizeSettings(null)).toEqual(DEFAULT_SETTINGS);
    const s = normalizeSettings({ skipExtensions: [".ZIP", "*.Iso", 5], skipSites: [" A.com "], minSizeBytes: -4 });
    expect(s.skipExtensions).toEqual(["zip", "iso"]);
    expect(s.skipSites).toEqual(["a.com"]);
    expect(s.minSizeBytes).toBe(0);
  });
  it("parses lines", () => expect(parseLines("a\n b ,c\n\n")).toEqual(["a", "b", "c"]));
});

describe("filename", () => {
  it("prefers browser name basename", () => expect(deriveFileName({ filename: "C:\\Users\\me\\x.zip", url: "https://a/b.bin" })).toBe("x.zip"));
  it("uses content-disposition", () => {
    expect(deriveFileName({ url: "https://a/dl?id=1", contentDisposition: 'attachment; filename="r p.pdf"' })).toBe("r p.pdf");
    expect(deriveFileName({ url: "https://a/dl", contentDisposition: "attachment; filename*=UTF-8''na%C3%AFve.txt" })).toBe("naïve.txt");
  });
  it("falls back to decoded URL segment and sanitizes", () => {
    expect(deriveFileName({ url: "https://a/b/my%20file.iso?x=1" })).toBe("my file.iso");
    expect(deriveFileName({ url: "https://a/b/..%2F..%2Fevil" })).not.toMatch(/[\\/]|^\./);
    expect(deriveFileName({ url: "https://a/" })).toBeUndefined();
  });
});

describe("messages", () => {
  it("builds an add request with only set fields", () => {
    expect(buildAddRequest({ url: "https://a/b" })).toEqual({ cmd: "add", url: "https://a/b", start: true });
    expect(buildAddRequest({ url: "u", cookies: [{ name: "a", value: "1" }, { name: "b", value: "2" }], fileName: "f", start: false })).toEqual({
      cmd: "add",
      url: "u",
      file_name: "f",
      cookies: "a=1; b=2",
      start: false,
    });
  });
});

describe("native", () => {
  it("parses reply shapes", () => {
    expect(parseResponse({ type: "added", id: 3 })).toEqual({ ok: true, kind: "added", id: 3 });
    expect(parseResponse({ type: "error", message: "x" })).toEqual({ ok: false, error: "x" });
    expect(parseResponse({ type: "added" }).ok).toBe(false);
    expect(parseResponse(undefined).ok).toBe(false);
    expect(parseResponse({ type: "wat" }).ok).toBe(false);
    expect(parseResponse({ type: "downloads", downloads: [] })).toMatchObject({ ok: true, kind: "downloads" });
  });
  it("times out a silent host", async () => {
    const r = await callHost(() => new Promise(() => {}), { cmd: "ping" }, 20);
    expect(r).toEqual({ ok: false, error: "host timed out" });
  });
});

describe("media detection", () => {
  const d = detectMedia;
  it("detects HLS, DASH and files", () => {
    expect(d({ url: "https://c/x/master.m3u8?t=1" })).toBe("hls");
    expect(d({ url: "https://c/x", contentType: "application/vnd.apple.mpegurl" })).toBe("hls");
    expect(d({ url: "https://c/x.mpd" })).toBe("dash");
    expect(d({ url: "https://c/x", contentType: "application/dash+xml; charset=utf-8" })).toBe("dash");
    expect(d({ url: "https://c/v", contentType: "video/mp4", contentLength: 5_000_000 })).toBe("file");
    expect(d({ url: "https://c/a", contentType: "audio/mpeg" })).toBe("file");
  });
  it("ignores segments, tiny chunks, non-media, non-http", () => {
    expect(d({ url: "https://c/seg1.ts", contentType: "video/mp2t" })).toBeNull();
    expect(d({ url: "https://c/s.m4s", contentType: "video/mp4" })).toBeNull();
    expect(d({ url: "https://c/v", contentType: "video/mp4", contentLength: 500 })).toBeNull();
    expect(d({ url: "https://c/a.html", contentType: "text/html" })).toBeNull();
    expect(d({ url: "blob:https://c/x", contentType: "video/mp4" })).toBeNull();
  });
  it("never detects YouTube or googlevideo", () => {
    expect(d({ url: "https://rr3---sn.googlevideo.com/videoplayback", contentType: "video/mp4" })).toBeNull();
    expect(d({ url: "https://www.youtube.com/api/manifest/hls_playlist/x.m3u8" })).toBeNull();
    expect(d({ url: "https://cdn.example/v.m3u8", pageUrl: "https://www.youtube.com/watch?v=abc" })).toBeNull();
    expect(d({ url: "https://cdn.example/v.m3u8", pageUrl: "https://m.youtube.com" })).toBeNull();
    expect(d({ url: "https://cdn.example/v.m3u8", pageUrl: "https://notyoutube.com" })).toBe("hls");
  });
  it("dedupes and caps entries", () => {
    let l = addMediaEntry([], { url: "a", kind: "hls", time: 1 });
    l = addMediaEntry(l, { url: "b", kind: "hls", time: 2 });
    l = addMediaEntry(l, { url: "a", kind: "hls", time: 3 });
    expect(l.map((x) => x.url)).toEqual(["a", "b"]);
    expect(addMediaEntry(l, { url: "c", kind: "hls", time: 4 }, 2).map((x) => x.url)).toEqual(["c", "a"]);
  });
});

describe("master playlist", () => {
  const txt = `#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360
low/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1280x720,CODECS="avc1.4d401f"
/abs/hi.m3u8
`;
  it("lists variants best first with absolute URLs", () => {
    const p = parseMasterPlaylist(txt, "https://c.example/v/master.m3u8");
    expect(p.drm).toBe(false);
    expect(p.variants.map((v) => [v.label, v.url])).toEqual([
      ["720p", "https://c.example/abs/hi.m3u8"],
      ["360p", "https://c.example/v/low/index.m3u8"],
    ]);
  });
  it("media playlist has no variants", () => {
    expect(parseMasterPlaylist("#EXTM3U\n#EXTINF:4,\nseg.ts\n", "https://c/p.m3u8").variants).toEqual([]);
  });
  it("flags DRM", () => {
    expect(parseMasterPlaylist('#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,KEYFORMAT="com.apple.streamingkeydelivery",URI="skd://k"\n', "https://c/p.m3u8").drm).toBe(true);
    expect(parseMasterPlaylist('#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI="k.key"\n', "https://c/p.m3u8").drm).toBe(false);
  });
});
