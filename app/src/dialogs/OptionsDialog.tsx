import { useState, type ReactNode } from "react";
import { Field, Modal } from "../components/Modal";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { fromDraft, OPTION_TABS, resetTab, toDraft, validateDraft, type Draft, type OptionsTab } from "../lib/options";
import type { Prefs } from "../api/types";
import { languageNames, setLang, useT, type Lang, type MessageKey } from "../i18n";

const TAB_KEY: Record<OptionsTab, MessageKey> = {
  general: "options.tab.general", fileTypes: "options.tab.fileTypes", saveTo: "options.tab.saveTo",
  downloads: "options.tab.downloads", connection: "options.tab.connection", proxy: "options.tab.proxy",
  sites: "options.tab.sites", sounds: "options.tab.sounds", browser: "options.tab.browser",
};

function Check(props: { label: string; checked: boolean; onChange(v: boolean): void }) {
  return (
    <label className="mb-2 flex items-center gap-2">
      <input type="checkbox" checked={props.checked} onChange={(e) => props.onChange(e.target.checked)} />
      {props.label}
    </label>
  );
}

function Num(props: { label: string; value: number; onChange(v: number): void; invalid?: boolean; min?: number; max?: number }) {
  return (
    <Field label={props.label}>
      <input type="number" className={`field ${props.invalid ? "border-bad" : ""}`} aria-invalid={props.invalid || undefined}
        min={props.min} max={props.max} value={Number.isNaN(props.value) ? "" : props.value} onChange={(e) => props.onChange(e.target.value === "" ? NaN : Number(e.target.value))} />
    </Field>
  );
}

export function OptionsDialog() {
  const { t } = useT();
  const close = useUi((s) => s.close);
  const core = useDownloads((s) => s.settings);
  const prefs = useDownloads((s) => s.prefs);
  const categories = useDownloads((s) => s.categories);
  const setSettings = useDownloads((s) => s.setSettings);
  const setPrefs = useDownloads((s) => s.setPrefs);
  const [tab, setTab] = useState<OptionsTab>("general");
  const [d, setD] = useState<Draft | null>(() => (core ? toDraft(core, prefs) : null));
  const [newSite, setNewSite] = useState({ host: "", username: "" });
  if (!d || !core) return null;

  const errors = validateDraft(d);
  const invalid = Object.keys(errors).length > 0;
  const setP = (patch: Partial<Prefs>) => setD({ ...d, prefs: { ...d.prefs, ...patch } });
  const setC = (patch: Partial<Draft["core"]>) => setD({ ...d, core: { ...d.core, ...patch } });

  const apply = async (): Promise<boolean> => {
    if (invalid) return false;
    const next = fromDraft(d);
    await setSettings(next.core);
    await setPrefs(next.prefs);
    setLang(next.prefs.language);
    return true;
  };

  let body: ReactNode = null;
  switch (tab) {
    case "general":
      body = (
        <>
          <Field label={t("options.language")}>
            <select className="field" value={d.prefs.language} onChange={(e) => setP({ language: e.target.value as Lang })}>
              {(Object.keys(languageNames) as Lang[]).map((l) => <option key={l} value={l}>{languageNames[l]}</option>)}
            </select>
          </Field>
          <Field label={t("options.theme")}>
            <select className="field" value={d.prefs.theme} onChange={(e) => setP({ theme: e.target.value as Prefs["theme"] })}>
              <option value="system">{t("options.theme.system")}</option>
              <option value="light">{t("options.theme.light")}</option>
              <option value="dark">{t("options.theme.dark")}</option>
            </select>
          </Field>
          <Check label={t("options.closeToTray")} checked={d.prefs.closeToTray} onChange={(v) => setP({ closeToTray: v })} />
          <Check label={t("options.startWithSystem")} checked={d.prefs.startWithSystem} onChange={(v) => setP({ startWithSystem: v })} />
          <Check label={t("options.showComplete")} checked={d.prefs.showCompleteDialog} onChange={(v) => setP({ showCompleteDialog: v })} />
        </>
      );
      break;
    case "fileTypes":
      body = (
        <>
          <p className="mb-3 text-xs text-muted">{t("options.fileTypes.hint")}</p>
          {categories.map((c) => (
            <Field key={c.id} label={`${c.name}: ${c.extensions}`}>
              <input className="field" aria-label={c.name} value={d.prefs.extraExtensions[String(c.id)] ?? ""}
                onChange={(e) => setP({ extraExtensions: { ...d.prefs.extraExtensions, [String(c.id)]: e.target.value.toLowerCase() } })} />
            </Field>
          ))}
        </>
      );
      break;
    case "saveTo":
      body = (
        <>
          <Field label={t("options.saveTo.default")}>
            <input className={`field ${errors.downloadDir ? "border-bad" : ""}`} aria-invalid={errors.downloadDir || undefined} value={d.core.downloadDir} onChange={(e) => setC({ downloadDir: e.target.value })} />
          </Field>
          <p className="mb-3 text-xs text-muted">{t("options.saveTo.hint")}</p>
          {categories.map((c) => (
            <Field key={c.id} label={c.name}>
              <input className="field" aria-label={`${c.name} folder`} placeholder={c.folder} value={d.prefs.saveTo[String(c.id)] ?? ""}
                onChange={(e) => setP({ saveTo: { ...d.prefs.saveTo, [String(c.id)]: e.target.value } })} />
            </Field>
          ))}
        </>
      );
      break;
    case "downloads":
      body = (
        <>
          <Num label={t("options.downloads.maxParallel")} value={d.core.maxParallel} invalid={errors.maxParallel} min={1} max={32} onChange={(v) => setC({ maxParallel: v })} />
          <Num label={t("options.downloads.connections")} value={d.core.connections} invalid={errors.connections} min={1} max={32} onChange={(v) => setC({ connections: v })} />
          <Num label={t("options.downloads.speedLimit")} value={d.speedLimitKb} invalid={errors.speedLimit} min={0} onChange={(v) => setD({ ...d, speedLimitKb: v })} />
        </>
      );
      break;
    case "connection":
      body = (
        <>
          <Num label={t("options.connection.perHost")} value={d.core.perHostCap} invalid={errors.perHostCap} min={1} max={32} onChange={(v) => setC({ perHostCap: v })} />
          <Field label={t("options.connection.userAgent")}>
            <input className="field" value={d.core.userAgent ?? ""} onChange={(e) => setC({ userAgent: e.target.value })} />
          </Field>
        </>
      );
      break;
    case "proxy":
      body = (
        <>
          <Field label={t("options.proxy.mode")}>
            <select className="field" value={d.prefs.proxyMode} onChange={(e) => setP({ proxyMode: e.target.value as Prefs["proxyMode"] })}>
              <option value="system">{t("options.proxy.system")}</option>
              <option value="none">{t("options.proxy.none")}</option>
              <option value="manual">{t("options.proxy.manual")}</option>
            </select>
          </Field>
          {d.prefs.proxyMode === "manual" && (
            <Field label={t("options.proxy.url")}>
              <input className={`field ${errors.proxyUrl ? "border-bad" : ""}`} aria-invalid={errors.proxyUrl || undefined} value={d.proxyUrl} onChange={(e) => setD({ ...d, proxyUrl: e.target.value })} />
            </Field>
          )}
        </>
      );
      break;
    case "sites":
      body = (
        <>
          <p className="mb-3 text-xs text-muted">{t("options.sites.hint")}</p>
          <ul className="mb-3">
            {d.prefs.siteLogins.map((s, i) => (
              <li key={`${s.host}-${i}`} className="flex items-center gap-2 border-b border-line py-1">
                <span className="flex-1 truncate">{s.host}</span><span className="flex-1 truncate">{s.username}</span>
                <button className="btn" aria-label={`${t("toolbar.delete")} ${s.host}`} onClick={() => setP({ siteLogins: d.prefs.siteLogins.filter((_, j) => j !== i) })}>×</button>
              </li>
            ))}
          </ul>
          <div className="flex gap-2">
            <input className="field" aria-label={t("options.sites.host")} placeholder={t("options.sites.host")} value={newSite.host} onChange={(e) => setNewSite({ ...newSite, host: e.target.value })} />
            <input className="field" aria-label={t("options.sites.user")} placeholder={t("options.sites.user")} value={newSite.username} onChange={(e) => setNewSite({ ...newSite, username: e.target.value })} />
            <button className="btn" disabled={!newSite.host.trim() || !newSite.username.trim()}
              onClick={() => { setP({ siteLogins: [...d.prefs.siteLogins, { host: newSite.host.trim(), username: newSite.username.trim() }] }); setNewSite({ host: "", username: "" }); }}>
              {t("options.sites.add")}
            </button>
          </div>
        </>
      );
      break;
    case "sounds":
      body = (
        <>
          <Check label={t("options.sounds.complete")} checked={d.prefs.soundOnComplete} onChange={(v) => setP({ soundOnComplete: v })} />
          <Check label={t("options.sounds.error")} checked={d.prefs.soundOnError} onChange={(v) => setP({ soundOnError: v })} />
        </>
      );
      break;
    case "browser":
      body = (
        <>
          <Check label={t("options.browser.enable")} checked={d.prefs.integrationEnabled} onChange={(v) => setP({ integrationEnabled: v })} />
          <Field label={t("options.browser.override")}>
            <select className="field" value={d.prefs.integrationOverrideKey} onChange={(e) => setP({ integrationOverrideKey: e.target.value as Prefs["integrationOverrideKey"] })}>
              <option value="none">{t("common.none")}</option><option value="alt">Alt</option><option value="ctrl">Ctrl</option><option value="shift">Shift</option>
            </select>
          </Field>
          <Num label={t("options.browser.minSize")} value={d.prefs.minFileSizeKb} invalid={errors.minFileSizeKb} min={0} onChange={(v) => setP({ minFileSizeKb: v })} />
          <p className="text-xs text-muted">{t("options.browser.status")}</p>
        </>
      );
  }

  return (
    <Modal
      title={t("options.title")}
      onClose={close}
      testId="options-dialog"
      width="w-[720px]"
      footer={
        <>
          {invalid && <span role="alert" className="me-auto text-xs text-bad">{t("options.invalid")}</span>}
          <button className="btn" onClick={() => setD(resetTab(d, tab, core))}>{t("common.reset")}</button>
          <button className="btn" onClick={close}>{t("common.cancel")}</button>
          <button className="btn" disabled={invalid} onClick={() => void apply()}>{t("common.apply")}</button>
          <button className="btn btn-primary" disabled={invalid} onClick={() => void apply().then((ok) => ok && close())}>{t("common.ok")}</button>
        </>
      }
    >
      <div className="flex gap-4">
        <div role="tablist" aria-orientation="vertical" className="w-44 shrink-0">
          {OPTION_TABS.map((k) => (
            <button key={k} role="tab" aria-selected={tab === k} onClick={() => setTab(k)}
              className={`block w-full rounded px-2 py-1.5 text-start ${tab === k ? "bg-sel font-medium" : "hover:bg-panel"}`}>
              {t(TAB_KEY[k])}
            </button>
          ))}
        </div>
        <div role="tabpanel" className="min-h-[300px] flex-1">{body}</div>
      </div>
    </Modal>
  );
}
