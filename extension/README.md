# Ferry browser extension

Manifest V3 extension for Chromium (Chrome, Edge, Brave, Opera) and Firefox, built from one TypeScript codebase.
It hands downloads and detected videos to the Ferry desktop app through the native messaging host `app.ferry.host` (`crates/ferry-host`).

## Build and test

Node 22 and npm.

```
npm install
npm run typecheck   # tsc --noEmit, strict
npm test            # vitest
npm run build       # writes dist/chromium and dist/firefox
```

## Load unpacked

- Chrome / Edge / Brave: open `chrome://extensions`, enable Developer mode, "Load unpacked", pick `dist/chromium`. Note the extension ID shown on the card.
- Firefox: open `about:debugging#/runtime/this-firefox`, "Load Temporary Add-on", pick `dist/firefox/manifest.json`. The add-on ID is `ferry@ferry.app` (set in `build.mjs`). Firefox MV3 treats host permissions as optional: grant "Access your data for all websites" in the add-on's permissions or cookies, video detection and link collection will not work.

## Register the native host

The browser can only start the host if a native messaging manifest allows your extension:

```
ferry-host --install --chrome-id <CHROME_EXTENSION_ID> --firefox-id ferry@ferry.app
```

Restart the browser afterwards. The popup shows "Connected to Ferry" when a ping to the app succeeds.

## Behaviour

- Downloads: on `downloads.onCreated` the extension sends URL, referrer, cookies, user agent and file name with `start: true`. The browser download is cancelled and erased only after the host replies `added`. If the host errors, times out or is not installed, the browser download continues untouched.
- Hold Alt while clicking to let the browser download. Skip lists (file types, sites), a minimum size (only when the browser knows the size) and a global switch are in the options page.
- Context menu: "Download with Ferry" (links, images, media) and "Download all links with Ferry".
- Video grabber: `webRequest` (observe only) records media responses and `.m3u8` / `.mpd` URLs per tab. A floating "Download this video" button appears on the page, with a quality list for HLS master playlists. DRM-protected playlists are hidden.
- YouTube: no YouTube features. `youtube.com`, `youtube-nocookie.com` and `googlevideo.com` are excluded from detection and from the content script (Chrome Web Store policy). Handle YouTube in the desktop app.

## Layout

`src/lib/` holds pure logic with no `chrome.*` calls (rules, filename, media, messages, native, handlers over an injected `Api`). `src/background.ts` is the only file that wires `Api` to `chrome.*`. Tests live in `test/` and use a fake `Api`.

## Status

Not yet tested in a live browser: only typecheck, unit tests and the build have run. No icons are included yet.
