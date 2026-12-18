import { useState } from "react";
import { getApi } from "../api";
import type { GrabbedFile } from "../api/types";
import { Field, Modal } from "../components/Modal";
import { useUi } from "../store/ui";
import { formatSize } from "../lib/format";
import { useT, type MessageKey } from "../i18n";

const STEPS: MessageKey[] = ["grab.step1", "grab.step2", "grab.step3", "grab.step4"];

export function GrabberDialog() {
  const { t, lang } = useT();
  const close = useUi((s) => s.close);
  const [step, setStep] = useState(0);
  const [startUrl, setStartUrl] = useState("");
  const [extensions, setExt] = useState("zip pdf mp4");
  const [depth, setDepth] = useState(1);
  const [sameDomain, setSame] = useState(true);
  const [found, setFound] = useState<GrabbedFile[]>([]);
  const [picked, setPicked] = useState<Set<string>>(new Set());

  const next = async () => {
    if (step === 2) {
      const list = await getApi().grabberPreview({ startUrl, extensions, depth, sameDomain });
      setFound(list);
      setPicked(new Set(list.map((f) => f.url)));
    }
    setStep(step + 1);
  };
  const finish = async () => {
    for (const f of found.filter((x) => picked.has(x.url))) await getApi().addDownload({ url: f.url, fileName: f.fileName });
    close();
  };
  const canNext = step === 0 ? /^https?:\/\/\S+$/i.test(startUrl.trim()) : true;

  return (
    <Modal title={`${t("grab.title")} — ${t(STEPS[step])}`} onClose={close} testId="grabber-dialog" width="w-[560px]"
      footer={<>
        <button className="btn" onClick={close}>{t("common.cancel")}</button>
        <button className="btn" disabled={step === 0} onClick={() => setStep(step - 1)}>{t("common.back")}</button>
        {step < 3 ? (
          <button className="btn btn-primary" disabled={!canNext} onClick={() => void next()}>{t("common.next")}</button>
        ) : (
          <button className="btn btn-primary" disabled={picked.size === 0} onClick={() => void finish()}>{t("grab.add")}</button>
        )}
      </>}>
      <ol className="mb-4 flex gap-2 text-xs" aria-label="steps">
        {STEPS.map((s, i) => (
          <li key={s} aria-current={i === step ? "step" : undefined} className={`flex-1 rounded px-2 py-1 text-center ${i === step ? "bg-accent text-accent-fg" : "bg-panel text-muted"}`}>{i + 1}. {t(s)}</li>
        ))}
      </ol>
      {step === 0 && <Field label={t("grab.startUrl")}><input className="field" autoFocus value={startUrl} onChange={(e) => setStartUrl(e.target.value)} placeholder="https://" /></Field>}
      {step === 1 && <Field label={t("grab.extensions")}><input className="field" value={extensions} onChange={(e) => setExt(e.target.value)} /></Field>}
      {step === 2 && (
        <>
          <Field label={t("grab.depth")}><input type="number" min={0} max={5} className="field" value={depth} onChange={(e) => setDepth(Number(e.target.value))} /></Field>
          <label className="flex items-center gap-2"><input type="checkbox" checked={sameDomain} onChange={(e) => setSame(e.target.checked)} />{t("grab.sameDomain")}</label>
        </>
      )}
      {step === 3 && (
        <div>
          <div className="mb-1 text-xs text-muted">{t("grab.preview")} ({found.length})</div>
          {found.length === 0 ? <p className="text-muted">{t("grab.none")}</p> : (
            <ul className="max-h-60 overflow-auto rounded border border-line">
              {found.map((f) => (
                <li key={f.url} className="flex items-center gap-2 px-2 py-1">
                  <input type="checkbox" aria-label={f.fileName} checked={picked.has(f.url)}
                    onChange={(e) => { const n = new Set(picked); if (e.target.checked) n.add(f.url); else n.delete(f.url); setPicked(n); }} />
                  <span className="flex-1 truncate">{f.fileName}</span>
                  <span className="text-xs text-muted">{formatSize(f.size, lang)}</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </Modal>
  );
}
