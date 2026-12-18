# Packaging

| File | Used for |
| --- | --- |
| `linux/postinst`, `linux/postrm` | `.deb` maintainer scripts: write/remove native messaging manifests for Chrome, Chromium, Edge and Firefox |
| `macos/entitlements.plist` | Hardened-runtime entitlements for signing and notarization |
| `windows/native-host.nsh` | NSIS installer hooks: registry keys for the native host and `ferry://` |

CI lives in `.github/workflows/` (`ci.yml` on every push, `release.yml` on `v*` tags).

## Secrets the release workflow expects

| Secret | Purpose |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY`, `..._PASSWORD` | Signs updates; the public key goes in `tauri.conf.json` |
| `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` | Developer ID signing and notarization (Apple Developer Program) |
| Windows code signing | Add your OV/EV certificate or Azure Trusted Signing settings to the Windows job; unsigned builds trigger SmartScreen |

## Before the first release

- Replace `__CHROME_EXTENSION_ID__` in `linux/postinst` with the published Chrome extension ID (or set `FERRY_CHROME_EXTENSION_ID` at install time), and write the matching `native-host/*.json` files for the Windows bundle.
- Wire the hooks and `postinst`/`postrm` into `app/src-tauri/tauri.conf.json` (`bundle.linux.deb.postInstallScript`, `bundle.windows.nsis.installerHooks`, `bundle.macOS.entitlements`) and bundle `ferry-host` and `ferry` as `externalBin` sidecars.
- None of these workflows or scripts has been run; the first tag push will be their first real test.
