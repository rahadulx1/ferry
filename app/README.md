# Ferry desktop app

React + TypeScript + Vite + Tailwind UI (TanStack Table with row virtualisation) in a Tauri 2 shell.
The shell hosts the same service as the CLI daemon (`ferry_cli::daemon::start`: `Manager` plus the
`ferry-ipc` socket server) inside the app process, so `ferry` and the native messaging host talk to
the running app.

## Develop

```sh
cd app
npm install
npm run dev          # browser only, uses the in-memory MOCK api (no Tauri needed)
npm run tauri dev    # full app (needs the Rust toolchain and Tauri's OS prerequisites)
npm run typecheck
npm test             # vitest + Testing Library (jsdom)
npm run build        # type check + production bundle into app/dist
cd src-tauri && cargo check && cargo clippy
```

`src-tauri` is a standalone Cargo project (own `[workspace]`), not a member of the root workspace.
Packaging (`npm run tauri build`) is not set up beyond the config in `tauri.conf.json`.

## Structure

```
src/api/        types.ts (the one typed Api), tauri.ts (invoke/listen), mock.ts (in-browser), index.ts (picks one)
src/store/      reducer.ts (pure), throttle.ts (4 progress updates/s), downloads.ts, ui.ts (zustand)
src/lib/        format, filter (tree nodes, search, sort), schedule (queue.schedule JSON), options, shortcuts, segments
src/i18n/       en.ts (source catalog), bn.ts, typed t(); logical CSS (ms-/pe-/start-) for RTL safety
src/components/ Toolbar, CategoryTree, DownloadList (28px virtual rows), ContextMenu, Modal, actions
src/dialogs/    Add URL, Progress, Complete, Properties, Options (9 tabs), Scheduler, Grabber
src-tauri/src/  lib.rs (setup, plugins, event relay), commands.rs, tray.rs
```

UI code never calls Tauri directly; everything goes through `getApi()`. Tests inject a mock with
`setApi(createMockApi({ autoTick: false }))`.

## Backend contract

Commands: `list_downloads`, `add_download`, `pause`, `resume`, `pause_all`, `remove`, `set_speed_limit`,
`get_settings`, `set_settings`, `list_categories`, `list_queues`, `update_queue`, `create_queue`,
`get_prefs`, `set_prefs`, `open_path`. Engine events are relayed on `ferry://event`; tray and deep-link
actions on `ferry://ui` and `ferry://deep-link`.

## Known gaps

- `set_settings` writes `settings.toml`; only the speed limit applies live, the rest on next start.
- UI preferences (theme, language, sounds, proxy mode, site logins, descriptions, per-category folders)
  live in `ui-prefs.json`; the engine does not read them yet. Sounds, autostart and close-to-tray
  toggles are stored but not wired (closing always hides to the tray).
- Queue schedules are persisted but nothing enforces start/stop times yet. After-finish `exit` works;
  `sleep`, `shutdown` are not performed.
- The progress dialog segment bar is derived from overall progress; the engine does not expose its
  segment map yet. The Grabber has no crawler behind it (preview is empty outside the mock).
- Not verified visually or on a running Tauri window.
