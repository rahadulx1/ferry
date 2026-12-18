import { useState } from "react";
import { getApi } from "../api";
import { Modal } from "../components/Modal";
import { actions } from "../components/actions";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { etaSeconds, formatEta, formatSize, formatSpeed, percent } from "../lib/format";
import { segmentsFor } from "../lib/segments";
import { useT } from "../i18n";

export function SegmentBar({ id, size, downloaded }: { id: number; size: number | null; downloaded: number }) {
  const segs = segmentsFor({ size, downloaded, status: "downloading" });
  return (
    <div className="flex h-3 gap-px overflow-hidden rounded bg-line" role="img" aria-label="segments" data-testid={`segbar-${id}`}>
      {segs.map((s) => (
        <div key={s.index} className="relative flex-1 bg-panel">
          <div className="absolute inset-y-0 start-0 bg-accent" style={{ width: `${s.done * 100}%` }} />
        </div>
      ))}
    </div>
  );
}

export function ProgressDialog({ id }: { id: number }) {
  const { t, lang } = useT();
  const d = useDownloads((s) => s.items[id]);
  const limiterOn = useDownloads((s) => s.limiterOn);
  const close = useUi((s) => s.close);
  const [details, setDetails] = useState(false);
  const [compact, setCompact] = useState(false);
  if (!d) return null;
  const p = percent(d.size, d.downloaded);
  const running = d.status === "downloading" || d.status === "queued";
  const segs = segmentsFor(d);

  return (
    <Modal
      title={`${t("progress.title")} ${p.toFixed(0)}%`}
      onClose={close}
      testId="progress-dialog"
      width={compact ? "w-[380px]" : "w-[560px]"}
      footer={
        <>
          <button className="btn" onClick={() => setCompact(!compact)}>{t("progress.compact")}</button>
          <button className="btn" onClick={() => setDetails(!details)}>{t("progress.details")}</button>
          <label className="me-auto flex items-center gap-1.5">
            <input type="checkbox" checked={limiterOn} onChange={() => void actions.toggleLimiter()} />
            {t("progress.limiter")}
          </label>
          <button className="btn" onClick={() => void (running ? getApi().pause(d.id) : getApi().resume(d.id))}>
            {running ? t("progress.pause") : t("toolbar.resume")}
          </button>
          <button className="btn" onClick={() => { void getApi().pause(d.id); close(); }}>{t("progress.cancel")}</button>
        </>
      }
    >
      <p className="mb-2 truncate font-medium" title={d.url}>{d.fileName}</p>
      <div className="mb-3 h-2 overflow-hidden rounded bg-line"><div className="h-full bg-accent" style={{ width: `${p}%` }} /></div>
      {!compact && (
        <dl className="mb-3 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
          <dt className="text-muted">{t("col.size")}</dt><dd>{formatSize(d.size, lang)}</dd>
          <dt className="text-muted">{t("progress.downloaded")}</dt><dd>{formatSize(d.downloaded, lang)} ({p.toFixed(1)}%)</dd>
          <dt className="text-muted">{t("progress.speed")}</dt><dd>{formatSpeed(d.speedBps, lang) || "—"}</dd>
          <dt className="text-muted">{t("progress.timeLeft")}</dt><dd>{formatEta(etaSeconds(d.size, d.downloaded, d.speedBps))}</dd>
          <dt className="text-muted">{t("progress.resume")}</dt><dd>{t("progress.resumeYes")}</dd>
        </dl>
      )}
      <SegmentBar id={d.id} size={d.size} downloaded={d.downloaded} />
      {details && !compact && (
        <table className="mt-3 w-full text-xs" data-testid="segment-table">
          <thead><tr className="text-start text-muted"><th className="text-start">{t("progress.segment")}</th><th className="text-start">{t("progress.done")}</th></tr></thead>
          <tbody>
            {segs.map((s) => <tr key={s.index}><td>{s.index + 1}</td><td>{(s.done * 100).toFixed(0)}%</td></tr>)}
          </tbody>
        </table>
      )}
    </Modal>
  );
}
