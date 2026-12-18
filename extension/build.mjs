// Builds dist/chromium and dist/firefox from one codebase.
import { build } from "esbuild";
import { cpSync, mkdirSync, rmSync, writeFileSync, readFileSync } from "node:fs";

const pkg = JSON.parse(readFileSync("package.json", "utf8"));
const NO_YT = ["*://*.youtube.com/*", "*://*.youtube-nocookie.com/*", "*://*.googlevideo.com/*"];

export function manifest(target) {
  const m = {
    manifest_version: 3,
    name: "Ferry Download Manager",
    version: pkg.version,
    description: "Send downloads and detected videos to the Ferry download manager.",
    permissions: ["downloads", "cookies", "nativeMessaging", "storage", "contextMenus", "scripting", "webRequest"],
    host_permissions: ["<all_urls>"],
    action: { default_title: "Ferry", default_popup: "popup.html" },
    options_ui: { page: "options.html", open_in_tab: true },
    content_scripts: [
      { matches: ["http://*/*", "https://*/*"], exclude_matches: NO_YT, js: ["content.js"], run_at: "document_start", all_frames: false },
    ],
  };
  if (target === "firefox") {
    m.background = { scripts: ["background.js"] };
    m.browser_specific_settings = { gecko: { id: "ferry@ferry.app", strict_min_version: "115.0" } };
  } else {
    m.background = { service_worker: "background.js" };
  }
  return m;
}

async function main() {
  for (const target of ["chromium", "firefox"]) {
    const out = `dist/${target}`;
    rmSync(out, { recursive: true, force: true });
    mkdirSync(out, { recursive: true });
    await build({
      entryPoints: { background: "src/background.ts", content: "src/content.ts", popup: "src/popup.ts", options: "src/options.ts" },
      outdir: out,
      bundle: true,
      format: "iife",
      target: "es2022",
      sourcemap: false,
      logLevel: "warning",
    });
    cpSync("static", out, { recursive: true });
    writeFileSync(`${out}/manifest.json`, JSON.stringify(manifest(target), null, 2));
    console.log(`built ${out}`);
  }
}
main().catch((e) => { console.error(e); process.exit(1); });
