# Rust download manager implementation plan

Dec 18, 2026 · @Rahadul Islam

## Name

Recommended name: **Ferry**. It is short, easy to say in English and Bangla, and fits the job: it carries files to you. It also nods to Rust, whose mascot is Ferris the crab. Use “Ferry Download Manager” as the full product name and `ferry` as the binary and package name.

| Name | Why it works |
| --- | --- |
| Ferry (recommended) | Short, meaningful, Rust nod, works as a CLI command |
| Haul | One syllable, suggests pulling big files fast |
| Swoop | Feels fast, good for a catch-the-download browser button |
| Oxly | From “oxide” (Rust), unique and easy to trademark |

Before committing, check the name against existing software trademarks, the GitHub and crates.io namespace, and a free .app or .io domain.

## Scope and goals

Ferry is a cross-platform download accelerator with the same purpose and feature set as Internet Download Manager (IDM): split downloads into parallel segments, resume anything, catch downloads from the browser, grab video, and queue and schedule jobs. It ships as a Windows .exe installer, a macOS .dmg and a Debian/Ubuntu .deb.

- **Speed:** up to 32 connections per file with dynamic segmentation, matching or beating IDM on the same link.
- **Footprint:** under 15 MB installer, under 60 MB RAM idle.
- **Familiar UX:** the classic layout IDM users know (toolbar, category sidebar, download list, progress dialog), drawn with your own icons, colours and name.
- **Platforms:** Windows 10/11 (x64, ARM64), macOS 12+ (Intel and Apple Silicon), Ubuntu 22.04+ / Debian 12+.

On the UI: copying IDM’s general layout and workflow is fine, but its logo, icons, name and exact artwork are its owner’s (Tonec). Use original visuals so the app can be published without trouble.

## Feature list

The table maps every major IDM feature to Ferry, with the release it lands in (MVP = first public build).

| Area | Feature | Release |
| --- | --- | --- |
| Engine | Multi-segment download (1 to 32 connections per file) | MVP |
| Engine | Dynamic segmentation: idle connections steal work from slow ones | MVP |
| Engine | Pause, resume, resume after crash or reboot | MVP |
| Engine | HTTP/HTTPS, HTTP/2, redirects, cookies, gzip | MVP |
| Engine | FTP/FTPS | v1.0 |
| Engine | Proxy (HTTP, SOCKS5, system proxy) | v1.0 |
| Engine | Global and per-download speed limiter | v1.0 |
| Engine | Authentication (Basic, Digest, saved site logins) | v1.0 |
| Engine | Refresh expired download link without losing progress | v1.0 |
| Engine | Checksum verify (MD5, SHA-1, SHA-256) | v1.0 |
| Browser | Catch downloads in Chrome, Edge, Brave, Firefox, Opera | MVP |
| Browser | “Download with Ferry” right-click menu | MVP |
| Browser | Floating video download button on pages with media | v1.0 |
| Browser | HLS (.m3u8) and DASH (.mpd) stream grab and merge | v1.0 |
| Browser | Clipboard monitoring for copied links | v1.0 |
| Organize | Categories by file type (Compressed, Documents, Music, Programs, Video) | MVP |
| Organize | Per-category save folders | MVP |
| Organize | Search, sort and filter the download list | MVP |
| Queues | Multiple queues, max parallel downloads per queue | v1.0 |
| Queues | Scheduler: start/stop times, days of week | v1.0 |
| Queues | After finish: shut down, sleep, exit app, run command | v1.0 |
| Grabber | Site grabber: crawl a page and download files by pattern | v1.1 |
| Grabber | Batch download from a URL pattern (file\[001-100\].zip) | v1.0 |
| Grabber | Import and export URL lists | v1.0 |
| System | Tray icon, notifications, start with OS | MVP |
| System | Auto-update | v1.0 |
| System | Optional antivirus scan after download (Windows Defender, ClamAV) | v1.1 |
| System | Dark and light themes, localisation (English, Bangla first) | v1.0 |
| System | Command-line interface (`ferry add <url>`) | v1.1 |
| YouTube | MP4 at best quality (up to 8K, 60 fps, HDR) with merged audio | v1.0 |
| YouTube | MP3 audio (best VBR or 320 kbps) with cover art and tags | v1.0 |
| YouTube | Quality picker, subtitles, chapters | v1.0 |
| YouTube | Playlists and channels | v1.1 |

## Tech stack

Build Ferry on **Tauri 2**: a Rust core with a small web-based UI. Tauri’s bundler already outputs .exe (NSIS) and .msi, .dmg and .app, and .deb and .AppImage from one config, which covers all three formats. The installer stays around 8 to 12 MB because it uses the OS web view instead of shipping Chromium.

A pure-Rust GUI (Slint, iced, egui) is the alternative. It gives a true native binary but slower UI work and weaker table, tray and multi-window support today. Keep it as a later option; the core engine will not change.

| Layer | Choice | Purpose |
| --- | --- | --- |
| App shell | Tauri 2 | Windows, tray, IPC, bundling, updater |
| UI | React + TypeScript + Vite | You already know React; fast to build dense tables |
| UI kit | Tailwind CSS, TanStack Table (virtualised) | Smooth list with thousands of rows |
| Async runtime | tokio | Thousands of concurrent connections |
| HTTP | reqwest (rustls, http2, cookies, gzip, socks) | Range requests and proxies |
| FTP | suppaftp | FTP and FTPS |
| Storage | SQLite via sqlx | Downloads, segments, queues, history |
| Settings | serde + TOML | Human-readable config file |
| Rate limit | governor (token bucket) | Global and per-download caps |
| Hashing | sha2, md-5, sha1 | Checksum verify |
| Streams | m3u8-rs, dash-mpd | Parse HLS and DASH playlists |
| Muxing | ffmpeg sidecar (LGPL build) | Merge video and audio tracks |
| Clipboard | arboard | Clipboard monitoring |
| Secrets | keyring | Store site passwords in the OS keychain |
| Logging | tracing + tracing-appender | Rolling log files |
| Tauri plugins | tray, notification, updater, single-instance, autostart, global-shortcut, deep-link, dialog, shell | OS integration |
| Browser extension | TypeScript, WebExtension Manifest V3 | One codebase for Chromium and Firefox |
| YouTube extraction | yt-dlp sidecar (official binary, self-updating) | Finds YouTube streams and downloads them |
| JS runtime | Deno sidecar | Required by yt-dlp for full YouTube support |

## Architecture

All downloads, whether caught in the browser, pasted in the UI or added from the terminal, go through one Rust engine. The UI only sends commands and draws progress events, so a UI crash never stops a download.

*Diagram: Every download path ends in the ferry-core engine (Ferry architecture · app, engine, browser bridge, storage)*

The browser extension reaches the app through ferry-host over a local socket; the engine owns all network, disk and database work.

## Download engine design

The engine is a standalone Rust crate (`ferry-core`) with no UI code, so it can be tested alone and reused by the CLI. It is where IDM’s speed comes from, so most of the effort goes here.

### Lifecycle of one download

1. **Probe:** send a `HEAD` (fall back to `GET` with `Range: bytes=0-0`). Read size, `Accept-Ranges`, `ETag`, `Last-Modified`, file name from `Content-Disposition` or the URL.
2. **Plan:** if ranges are supported and size is known, pre-allocate the file and split it into N segments (default 8, max 32). Otherwise use one stream with no resume.
3. **Run:** one tokio task per segment, each streaming its byte range into the file at its offset through a shared writer task (positional writes, 1 MB buffers).
4. **Rebalance (dynamic segmentation):** when a task finishes, it takes the largest remaining segment and splits it in half, starting a new connection on the back half. This is the core of IDM’s “intelligent segmentation” and keeps every connection busy to the end.
5. **Persist:** every 2 seconds and on pause, save each segment’s start, end and bytes done to SQLite. The partial file uses a `.ferry` extension until complete.
6. **Finish:** flush, optionally verify checksum, rename to the final name, move to the category folder, fire notification and post-actions.

### Key rules

- **Resume safety:** on resume, re-probe and compare `ETag` / `Last-Modified` / size. If changed, warn and offer to restart.
- **Expired links:** if the server returns 403/410 mid-download, show “Refresh address”; the user pastes or re-catches a new link and segments continue.
- **Retries:** exponential backoff per segment (1s, 2s, 4s… up to 10 tries), without failing the whole file.
- **Per-host connection cap:** respect a max per server (default 8) so sites do not block the user.
- **Speed limiter:** a token bucket shared across all tasks, plus an optional bucket per download.
- **Disk:** check free space before allocating; use sparse files where the OS supports them.
- **Events:** the engine emits progress events (bytes, speed, ETA, segment map) through a channel; the UI subscribes and throttles updates to 4 per second.

## Browser integration

IDM catches downloads through a browser extension that talks to the desktop app. Ferry does the same with a Manifest V3 extension and a native messaging host.

- **Extension (one codebase):** published to the Chrome Web Store (also covers Edge, Brave, Opera) and Firefox Add-ons.
- **Catching:** listen to `chrome.downloads.onCreated`, cancel the browser download, and send URL, referrer, cookies, user agent and file name to Ferry. Users can hold Alt to let the browser download instead, and set file types and sites to skip.
- **Context menu:** “Download with Ferry”, “Download all links with Ferry”.
- **Video grabber:** watch network requests (`webRequest`) for media types and `.m3u8` / `.mpd` playlists. Show a small floating “Download this video” button over the player with quality choices.
- **Transport:** the native messaging host is a tiny `ferry-host` binary that the browser starts; it forwards JSON messages to the running app over a local socket (named pipe on Windows, Unix socket on macOS and Linux). If the app is not running, the host launches it.
- **Install:** the installer writes the native messaging manifest for each browser (registry keys on Windows, JSON files under the browser’s `NativeMessagingHosts` folder on macOS and Linux).
- **Fallback:** a `ferry://` deep link and a localhost HTTP endpoint with a random token, for browsers where native messaging fails.

DRM-protected streams (Netflix, Spotify and similar) are out of scope and must be skipped.

## YouTube to MP4 and MP3

Ferry downloads YouTube videos as MP4 at the best quality the upload has (up to 4K or 8K, 60 fps and HDR) and audio as MP3. It uses [yt-dlp](https://github.com/yt-dlp/yt-dlp) to read the page and fetch the streams, and ffmpeg to join and convert them. Ferry wraps both in its normal queue, progress dialog and categories, so YouTube jobs look and behave like any other download.

Max quality always means merging. YouTube serves only low resolutions as one file with sound; 1080p and above come as separate video-only and audio-only streams, and resolutions above 1080p are VP9 or AV1, not H.264. Ferry downloads both streams and remuxes them into MP4 without re-encoding, so nothing is lost.

### How a YouTube download runs

1. The user pastes a link, or the clipboard monitor catches one.
2. Ferry runs `yt-dlp -J <url>` and reads the title, thumbnail, chapters and full format list.
3. A quality picker opens with two tabs, Video (MP4) and Audio (MP3), listing every real resolution and bitrate the video offers.
4. Ferry starts yt-dlp with the chosen format and `-N 8` (8 parallel fragments), and reads its progress output to draw Ferry’s own progress dialog, speed and ETA.
5. ffmpeg merges video and audio into MP4, or converts audio to MP3, and embeds thumbnail, title, chapters and subtitles.
6. The file is moved to the Video or Music category folder.

yt-dlp does the network part for YouTube instead of Ferry’s segment engine, because YouTube stream URLs carry challenge tokens and expire, and yt-dlp already handles refresh and client switching.

### Format choices

| Option | What Ferry fetches | yt-dlp arguments |
| --- | --- | --- |
| MP4 · Best quality (default) | Best video stream (AV1 or VP9 above 1080p) + best AAC audio, remuxed to MP4 | `-f "bv*+ba[ext=m4a]/bv*+ba/b" --merge-output-format mp4` |
| MP4 · Most compatible | H.264 video + AAC audio, plays on any TV or phone (usually tops out at 1080p) | `-S "vcodec:h264,res,acodec:aac" --merge-output-format mp4` |
| MP4 · Pick resolution | 2160p, 1440p, 1080p, 720p and so on, from the format list | `-f "bv*[height<=1440]+ba[ext=m4a]"` |
| MP3 · Best | Best audio stream converted to highest-quality VBR MP3 | `-x --audio-format mp3 --audio-quality 0` |
| MP3 · 320 kbps | Best audio stream converted to 320 kbps CBR MP3 | `-x --audio-format mp3 --audio-quality 320K` |
| Audio · Original | Best audio as YouTube serves it (M4A or Opus), no conversion | `-f ba -x` |

All MP4 and MP3 options also pass `--embed-thumbnail --embed-metadata --embed-chapters`. Two things to tell users in the picker: AV1 and VP9 files above 1080p may need VLC or an AV1 codec on older systems, and YouTube’s audio is already compressed, so MP3 at 320 kbps keeps all of it but cannot add quality.

### Extras

- Playlists and channels: list every item with checkboxes, number files in playlist order.
- Subtitles: embed in MP4 or save as .srt, any language the video has.
- MP3 tags: title, artist, cover art from the thumbnail.
- Age-restricted or members-only videos the user can already watch: pass cookies from the user’s own browser with `--cookies-from-browser`.
- Shorts, and live streams once they have ended.

### Bundling and updates

- Ship three sidecar binaries per OS: yt-dlp, Deno and ffmpeg (LGPL build with an MP3 encoder).
- Deno is required: since [yt-dlp 2025.11.12](https://github.com/yt-dlp/yt-dlp/issues/15012), full YouTube support needs an external JavaScript runtime (Deno recommended) plus the yt-dlp-ejs component, which the official yt-dlp binaries already include. Without one, formats go missing or downloads fail.
- YouTube changes often break downloads until yt-dlp releases a fix. Ferry checks yt-dlp’s GitHub releases daily and replaces the sidecar on its own, without a full app update.
- To keep the installer small, offer “Download YouTube components” on first use instead of bundling them.

### Store and legal limits

- Keep YouTube features out of the Chrome and Edge extension. The Chrome Web Store [rejects extensions for facilitating download of YouTube media](https://groups.google.com/a/chromium.org/g/chromium-extensions/c/K17UE-7Bjgs), even when that is only one feature. YouTube grabbing lives in the desktop app (paste link, clipboard).
- YouTube’s terms allow downloading only where YouTube or the rights holder permits it. Present the feature for your own uploads, Creative Commons videos and content you have rights to, and say so in Ferry’s terms of use.

## UI/UX plan

The UI follows the IDM workflow an existing user already knows, with a cleaner modern look and original icons.

| Window | What it shows | Key interactions |
| --- | --- | --- |
| Main window | Toolbar (Add URL, Resume, Stop, Stop all, Delete, Options, Scheduler, Start/Stop queue, Grabber); category tree on the left (All, Unfinished, Finished, Queues, file-type categories); download list on the right (File name, Size, Status, Time left, Speed, Last try, Description) | Double-click opens file; right-click menu; drag a link onto the window to add; multi-select; column sort and resize |
| Download file info dialog | Shown when a download is caught: URL, category, save path, file name, description, size | “Start download”, “Download later” (add to queue), “Cancel”; remember category choice |
| Progress dialog | Size, downloaded, speed, time left, resume support; segment bar showing each connection; per-connection table | Pause, Cancel, Show details, Speed limiter toggle; collapses to a compact mode |
| Download complete dialog | File name, size, path | Open, Open with, Open folder, Close; “Don’t show again” |
| Options | Tabs: General, File types, Save to, Downloads, Connection, Proxy, Sites logins, Dial-up/VPN, Sounds, Browser integration | Live validation; reset per tab |
| Scheduler | Queue list, start/stop time, days, files in queue, after-finish action | Drag to reorder files in queue |
| Grabber wizard | 4 steps: start page, filters, depth and rules, confirm | Preview list of files found |
| Floating video button | Injected by the extension over the player | Pick quality, download |
| Tray menu | Speed limiter on/off, Pause all, Add URL, Exit | Left click shows main window |

Design rules: compact density (28 px rows) like IDM, system font per OS, keyboard shortcuts for every toolbar action (Ctrl+N add, Space pause/resume, Delete remove), full dark mode, and right-to-left safe layout for later languages.

## Data, settings and project structure

Use a Cargo workspace so the engine, app, CLI and browser host share code.

```
ferry/
  Cargo.toml              # workspace
  crates/
    ferry-core/           # engine: probe, segments, scheduler, limiter, storage
    ferry-video/          # HLS/DASH parsing, ffmpeg merge
    ferry-ipc/            # message types shared by app, host and CLI
    ferry-host/           # native messaging host binary
    ferry-cli/            # `ferry add/list/pause`
  app/
    src-tauri/            # Tauri commands, tray, windows, updater
    src/                  # React UI (windows, components, stores)
  extension/              # MV3 extension (Chromium + Firefox builds)
  packaging/              # icons, NSIS script, dmg background, deb control files
  .github/workflows/      # CI and release
```

SQLite tables (in the OS app-data folder):

| Table | Main columns |
| --- | --- |
| downloads | id, url, referrer, file\_name, save\_path, size, status, category\_id, queue\_id, etag, last\_modified, created\_at, finished\_at |
| segments | download\_id, idx, start, end, done |
| categories | id, name, extensions, folder |
| queues | id, name, max\_parallel, schedule (JSON), after\_finish |
| site\_logins | host pattern, username (password in OS keychain) |
| headers | download\_id, cookies, user\_agent, extra headers |

Settings live in `settings.toml` next to the database, versioned with a `schema` number so upgrades can migrate them.

## Packaging and release

Tauri’s bundler builds all three formats; each one must be built on its own OS, so CI uses three GitHub Actions runners with `tauri-apps/tauri-action`.

| Format | Built on | Bundle target | Signing | Extra steps |
| --- | --- | --- | --- | --- |
| .exe (Windows) | windows-latest | `nsis` (also `msi` for companies) | Code-signing certificate (OV, EV or Azure Trusted Signing) to avoid SmartScreen warnings | Installer registers native messaging host, `ferry://` protocol, autostart option; bundle WebView2 bootstrapper |
| .dmg (macOS) | macos-latest | `dmg`, `app` as universal binary (x64 + arm64) | Apple Developer ID certificate + notarization (Apple Developer Program membership) | Hardened runtime; entitlements for network; install host manifest on first launch |
| .deb (Linux) | ubuntu-22.04 | `deb` (also `appimage`) | GPG-sign the apt repo | Depends on `libwebkit2gtk-4.1-0`; postinst writes host manifests for Chrome, Chromium, Firefox |

Release flow:

1. Push a tag `v1.2.0`.
2. CI runs tests on all three OSes, then builds and signs each bundle.
3. CI uploads installers and a `latest.json` to a GitHub Release.
4. The Tauri updater in installed apps reads `latest.json`, verifies the update signature, and offers the update.
5. Publish the extension to the Chrome Web Store and Firefox Add-ons from the same tag.

Plan for cost and time on signing: the Apple membership and a Windows certificate are yearly fees, and notarization and SmartScreen reputation take a few weeks to settle.

## Roadmap

Plan for about 26 weeks to a public v1.0 and 30 weeks to v1.1, working full time alone. Part-time work roughly doubles this.

*Diagram: v1.0 ships after about 26 weeks; the engine comes first (Roadmap · 6 phases, 2 gates, about 30 weeks)*

The MVP beta gate needs a working catch-and-download loop on all three OSes; the v1.0 gate needs signed installers and the full feature table marked v1.0.

## Testing, risks and legal notes

Testing:

- **Engine unit tests:** segment split and merge, resume after kill, rebalance logic, limiter accuracy.
- **Local test server:** an axum server in tests that serves ranges, drops connections, throttles, changes the ETag, and returns 403 mid-file.
- **Speed benchmark:** compare Ferry against IDM, the browser and aria2 on the same 1 GB file, 5 runs each.
- **Soak test:** 200 queued downloads over 24 hours; watch memory and file integrity (hash every file).
- **UI tests:** Playwright on the React views; manual checklist per OS before each release.
- **Extension tests:** catch rules per browser, video detection on common HLS players.

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Chrome MV3 limits on intercepting downloads | Catching breaks on Chrome updates | Use the `downloads` API (stable in MV3), keep context-menu fallback, track Chromium release notes |
| Unsigned builds flagged by SmartScreen / Gatekeeper | Users cannot install | Budget for certificates before the first public release |
| Servers blocking many connections | Slow or failed downloads | Per-host connection cap, auto-reduce on 429/503 |
| WebView differences (WebView2, WKWebView, WebKitGTK) | UI bugs on one OS | Test each OS in CI; avoid bleeding-edge CSS |
| ffmpeg licensing | Legal exposure | Ship an LGPL build as a separate sidecar binary and include its licence |
| Trade dress / name confusion with IDM | Takedown | Original name, icons and artwork; never call it “IDM” in store listings |
| Chrome Web Store rejects YouTube download features | Extension rejected or removed | No YouTube features in the Chromium extension; handle YouTube in the desktop app |
| YouTube changes break extraction | YouTube downloads fail until a fix ships | Daily yt-dlp self-update; clear “Update YouTube components” message on failure |

Video downloading must respect site terms: skip DRM content, and present YouTube downloads for content the user owns or has rights to (see YouTube to MP4 and MP3).
