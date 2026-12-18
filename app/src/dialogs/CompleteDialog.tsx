import { useState } from "react";
import { getApi } from "../api";
import { Modal } from "../components/Modal";
import { actions } from "../components/actions";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { formatSize } from "../lib/format";
import { useT } from "../i18n";

export function CompleteDialog({ id }: { id: number }) {
  const { t, lang } = useT();
  const d = useDownloads((s) => s.items[id]);
  const prefs = useDownloads((s) => s.prefs);
  const setPrefs = useDownloads((s) => s.setPrefs);
  const close = useUi((s) => s.close);
  const [dontShow, setDontShow] = useState(false);
  if (!d) return null;
  const done = () => {
    if (dontShow) void setPrefs({ ...prefs, showCompleteDialog: false });
    close();
  };
  return (
    <Modal
      title={t("complete.title")}
      onClose={done}
      testId="complete-dialog"
      width="w-[460px]"
      footer={
        <>
          <label className="me-auto flex items-center gap-1.5">
            <input type="checkbox" checked={dontShow} onChange={(e) => setDontShow(e.target.checked)} />
            {t("complete.dontShow")}
          </label>
          <button className="btn btn-primary" onClick={() => { void actions.openFile(d); done(); }}>{t("complete.open")}</button>
          <button className="btn" onClick={() => void getApi().openPath(d.savePath)}>{t("complete.openWith")}</button>
          <button className="btn" onClick={() => { void actions.openFolder(d); done(); }}>{t("complete.openFolder")}</button>
          <button className="btn" onClick={done}>{t("common.close")}</button>
        </>
      }
    >
      <p className="font-medium">{d.fileName}</p>
      <p className="text-muted">{formatSize(d.size, lang)}</p>
      <p className="mt-1 break-all text-xs text-muted">{d.savePath}</p>
    </Modal>
  );
}
