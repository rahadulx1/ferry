import { useState } from "react";
import { Field, Modal } from "../components/Modal";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { formatSize } from "../lib/format";
import { useT } from "../i18n";

export function PropertiesDialog({ id }: { id: number }) {
  const { t, lang } = useT();
  const d = useDownloads((s) => s.items[id]);
  const prefs = useDownloads((s) => s.prefs);
  const setPrefs = useDownloads((s) => s.setPrefs);
  const close = useUi((s) => s.close);
  const [desc, setDesc] = useState(d?.description ?? "");
  if (!d) return null;
  const save = async () => {
    await setPrefs({ ...prefs, descriptions: { ...prefs.descriptions, [String(id)]: desc } });
    useDownloads.setState((s) => ({ items: { ...s.items, [id]: { ...s.items[id], description: desc } } }));
    close();
  };
  return (
    <Modal title={d.fileName} onClose={close} testId="properties-dialog" footer={
      <>
        <button className="btn" onClick={close}>{t("common.cancel")}</button>
        <button className="btn btn-primary" onClick={() => void save()}>{t("common.save")}</button>
      </>
    }>
      <Field label={t("add.url")}><input readOnly className="field" value={d.url} /></Field>
      <Field label={t("add.saveTo")}><input readOnly className="field" value={d.savePath} /></Field>
      <Field label={t("add.size")}><input readOnly className="field" value={formatSize(d.size, lang)} /></Field>
      <Field label={t("add.description")}><input className="field" value={desc} onChange={(e) => setDesc(e.target.value)} /></Field>
    </Modal>
  );
}
