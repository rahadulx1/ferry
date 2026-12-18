import { useState } from "react";
import { getApi } from "../api";
import { Field, Modal } from "../components/Modal";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { useT } from "../i18n";

export const URL_RE = /^(https?|ftp):\/\/\S+$/i;

export function parseUrls(text: string): { urls: string[]; invalid: string[] } {
  const lines = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
  return { urls: lines.filter((l) => URL_RE.test(l)), invalid: lines.filter((l) => !URL_RE.test(l)) };
}

export function AddUrlDialog({ initialUrl }: { initialUrl?: string }) {
  const { t } = useT();
  const close = useUi((s) => s.close);
  const categories = useDownloads((s) => s.categories);
  const queues = useDownloads((s) => s.queues);
  const prefs = useDownloads((s) => s.prefs);
  const setPrefs = useDownloads((s) => s.setPrefs);
  const [text, setText] = useState(initialUrl ?? "");
  const [catId, setCatId] = useState<string>("auto");
  const [dir, setDir] = useState("");
  const [fileName, setFileName] = useState("");
  const [description, setDescription] = useState("");
  const [queueId, setQueueId] = useState<number>(queues[0]?.id ?? 1);
  const [error, setError] = useState<string | null>(null);

  const { urls, invalid } = parseUrls(text);
  const valid = urls.length > 0 && invalid.length === 0;

  const submit = async (start: boolean) => {
    if (!valid) {
      setError(t("add.invalidUrl"));
      return;
    }
    const cat = categories.find((c) => String(c.id) === catId);
    const target = dir.trim() || (cat ? (prefs.saveTo[String(cat.id)] || cat.folder) : undefined);
    try {
      const descs = { ...prefs.descriptions };
      for (const url of urls) {
        const id = await getApi().addDownload({
          url, start, queueId, dir: target || undefined,
          fileName: urls.length === 1 && fileName.trim() ? fileName.trim() : undefined,
          description: description || undefined,
        });
        if (description) descs[String(id)] = description;
      }
      if (description) await setPrefs({ ...prefs, descriptions: descs });
      close();
    } catch (e) {
      setError(t("dialog.error", { message: String(e) }));
    }
  };

  return (
    <Modal
      title={t("add.title")}
      onClose={close}
      testId="add-dialog"
      footer={
        <>
          <button className="btn" onClick={close}>{t("common.cancel")}</button>
          <button className="btn" disabled={!valid} onClick={() => void submit(false)}>{t("add.later")}</button>
          <button className="btn btn-primary" disabled={!valid} onClick={() => void submit(true)}>{t("add.start")}</button>
        </>
      }
    >
      <Field label={t("add.url")}>
        <textarea className="field h-20 font-mono text-xs" autoFocus value={text} onChange={(e) => { setText(e.target.value); setError(null); }} />
      </Field>
      {(error || (text.trim() && invalid.length > 0)) && <p role="alert" className="-mt-2 mb-3 text-xs text-bad">{error ?? t("add.invalidUrl")}</p>}
      <div className="grid grid-cols-2 gap-3">
        <Field label={t("add.category")}>
          <select className="field" value={catId} onChange={(e) => setCatId(e.target.value)}>
            <option value="auto">{t("add.autoCategory")}</option>
            {categories.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
          </select>
        </Field>
        <Field label={t("sched.queues")}>
          <select className="field" value={queueId} onChange={(e) => setQueueId(Number(e.target.value))}>
            {queues.map((q) => <option key={q.id} value={q.id}>{q.name}</option>)}
          </select>
        </Field>
      </div>
      <Field label={t("add.saveTo")}><input className="field" value={dir} onChange={(e) => setDir(e.target.value)} placeholder={prefs.saveTo[catId] ?? ""} /></Field>
      <Field label={t("add.fileName")}><input className="field" value={fileName} disabled={urls.length > 1} onChange={(e) => setFileName(e.target.value)} /></Field>
      <Field label={t("add.description")}><input className="field" value={description} onChange={(e) => setDescription(e.target.value)} /></Field>
    </Modal>
  );
}
