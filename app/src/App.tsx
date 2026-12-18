import { useEffect } from "react";
import { getApi } from "./api";
import { Toolbar } from "./components/Toolbar";
import { CategoryTree } from "./components/CategoryTree";
import { DownloadList } from "./components/DownloadList";
import { Dialogs } from "./components/Dialogs";
import { actions } from "./components/actions";
import { onCompleted, useDownloads } from "./store/downloads";
import { useUi } from "./store/ui";
import { matchShortcut } from "./lib/shortcuts";
import { setLang, useT } from "./i18n";

function applyTheme(theme: "system" | "light" | "dark") {
  const dark = theme === "dark" || (theme === "system" && typeof matchMedia !== "undefined" && matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
}

export function App() {
  const { t } = useT();
  const load = useDownloads((s) => s.load);
  const connect = useDownloads((s) => s.connect);
  const prefs = useDownloads((s) => s.prefs);
  const items = useDownloads((s) => s.items);
  const limiterOn = useDownloads((s) => s.limiterOn);
  const loaded = useDownloads((s) => s.loaded);

  useEffect(() => {
    let off: (() => void) | undefined;
    let offUi: (() => void) | undefined;
    let dead = false;
    void (async () => {
      await load();
      const o = await connect();
      const u = await getApi().onUiAction((a) => {
        if (a === "add-url") actions.addUrl();
        else if (a === "limiter-on") useDownloads.getState().setLimiter(true);
        else if (a === "limiter-off") useDownloads.getState().setLimiter(false);
        else if (typeof a === "object") actions.addUrl(a.deepLink.replace(/^ferry:\/\/(add\?url=)?/, ""));
      });
      if (dead) { o(); u(); } else { off = o; offUi = u; }
    })();
    return () => { dead = true; off?.(); offUi?.(); };
  }, [load, connect]);

  useEffect(() => {
    applyTheme(prefs.theme);
    setLang(prefs.language);
    if (prefs.theme !== "system" || typeof matchMedia === "undefined") return;
    const mq = matchMedia("(prefers-color-scheme: dark)");
    const h = () => applyTheme("system");
    mq.addEventListener?.("change", h);
    return () => {
      mq.removeEventListener?.("change", h);
    };
  }, [prefs.theme, prefs.language]);

  // Open the "complete" dialog when a download finishes, unless another dialog is up.
  useEffect(
    () =>
      onCompleted((id) => {
        const ui = useUi.getState();
        if (useDownloads.getState().prefs.showCompleteDialog && (ui.dialog === null || (ui.dialog.kind === "progress" && ui.dialog.id === id))) {
          ui.open({ kind: "complete", id });
        }
      }),
    [],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const ui = useUi.getState();
      const action = matchShortcut(e, { modalOpen: ui.dialog !== null });
      if (!action) return;
      e.preventDefault();
      switch (action) {
        case "addUrl": actions.addUrl(); break;
        case "togglePause": void actions.togglePause(); break;
        case "remove": void actions.remove(); break;
        case "selectAll": ui.selectAll(Object.keys(useDownloads.getState().items).map(Number)); break;
        case "find": document.getElementById("search-box")?.focus(); break;
        case "options": ui.open({ kind: "options" }); break;
        case "escape": if (ui.dialog) ui.close(); else ui.select([]); break;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const all = Object.values(items);
  const active = all.filter((d) => d.status === "downloading").length;

  return (
    <div className="flex h-full flex-col">
      <Toolbar />
      <div className="flex min-h-0 flex-1">
        <CategoryTree />
        {loaded && <DownloadList />}
      </div>
      <footer className="flex items-center gap-4 border-t border-line bg-panel px-3 py-1 text-xs text-muted">
        <span>{t("status.bar", { count: all.length, active })}</span>
        {limiterOn && <span className="text-warn">{t("status.limiterOn")}</span>}
      </footer>
      <Dialogs />
    </div>
  );
}
