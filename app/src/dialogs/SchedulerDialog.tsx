import { useEffect, useState } from "react";
import { getApi } from "../api";
import type { Queue } from "../api/types";
import { Field, Modal } from "../components/Modal";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { AFTER_FINISH, parseSchedule, serializeSchedule, validateSchedule, type Schedule } from "../lib/schedule";
import { useT, type MessageKey } from "../i18n";

export function SchedulerDialog() {
  const { t } = useT();
  const close = useUi((s) => s.close);
  const queues = useDownloads((s) => s.queues);
  const setQueues = useDownloads((s) => s.setQueues);
  const items = useDownloads((s) => s.items);
  const [qid, setQid] = useState<number>(queues[0]?.id ?? 1);
  const queue = queues.find((q) => q.id === qid);
  const [sched, setSched] = useState<Schedule>(() => parseSchedule(queue?.schedule));
  const [after, setAfter] = useState(queue?.afterFinish ?? "none");
  const [maxParallel, setMax] = useState(queue?.maxParallel ?? 4);
  const [error, setError] = useState(false);

  useEffect(() => {
    const q = useDownloads.getState().queues.find((x) => x.id === qid);
    setSched(parseSchedule(q?.schedule));
    setAfter(q?.afterFinish ?? "none");
    setMax(q?.maxParallel ?? 4);
    setError(false);
  }, [qid]);

  const days = t("sched.dayNames").split(",");
  const files = Object.values(items).filter((d) => d.queueId === qid);

  const save = async () => {
    if (!queue || validateSchedule(sched) || maxParallel < 1) {
      setError(true);
      return;
    }
    const next: Queue = { ...queue, schedule: serializeSchedule(sched), afterFinish: after, maxParallel };
    await getApi().updateQueue(next);
    setQueues(queues.map((q) => (q.id === next.id ? next : q)));
    close();
  };
  const newQueue = async () => {
    const id = await getApi().createQueue(`${t("sched.newQueue")} ${queues.length + 1}`, 2);
    setQueues(await getApi().listQueues());
    setQid(id);
  };

  return (
    <Modal title={t("sched.title")} onClose={close} testId="scheduler-dialog" width="w-[640px]"
      footer={<>
        <button className="btn" onClick={close}>{t("common.cancel")}</button>
        <button className="btn btn-primary" onClick={() => void save()}>{t("common.save")}</button>
      </>}>
      <div className="flex gap-4">
        <div className="w-40 shrink-0">
          <div className="mb-1 text-xs text-muted">{t("sched.queues")}</div>
          <ul className="mb-2 rounded border border-line">
            {queues.map((q) => (
              <li key={q.id}>
                <button className={`block w-full px-2 py-1 text-start ${q.id === qid ? "bg-sel" : "hover:bg-panel"}`} onClick={() => setQid(q.id)}>{q.name}</button>
              </li>
            ))}
          </ul>
          <button className="btn w-full" onClick={() => void newQueue()}>{t("sched.newQueue")}</button>
        </div>
        <div className="min-w-0 flex-1">
          <label className="mb-3 flex items-center gap-2">
            <input type="checkbox" checked={sched.enabled} onChange={(e) => setSched({ ...sched, enabled: e.target.checked })} />
            {t("sched.enabled")}
          </label>
          <div className="grid grid-cols-2 gap-3">
            <Field label={t("sched.start")}>
              <input type="time" className="field" value={sched.start} onChange={(e) => setSched({ ...sched, start: e.target.value })} />
            </Field>
            <Field label={t("sched.stop")}>
              <input type="time" className="field" value={sched.stop ?? ""} onChange={(e) => setSched({ ...sched, stop: e.target.value || null })} />
              <span className="text-xs text-muted">{sched.stop ? "" : t("sched.noStop")}</span>
            </Field>
          </div>
          <fieldset className="mb-3">
            <legend className="mb-1 text-xs text-muted">{t("sched.days")}</legend>
            <div className="flex flex-wrap gap-2">
              {days.map((name, i) => (
                <label key={i} className="flex items-center gap-1">
                  <input type="checkbox" checked={sched.days.includes(i)}
                    onChange={(e) => setSched({ ...sched, days: e.target.checked ? [...sched.days, i] : sched.days.filter((x) => x !== i) })} />
                  {name}
                </label>
              ))}
            </div>
          </fieldset>
          <div className="grid grid-cols-2 gap-3">
            <Field label={t("sched.maxParallel")}>
              <input type="number" min={1} max={32} className="field" value={maxParallel} onChange={(e) => setMax(Number(e.target.value))} />
            </Field>
            <Field label={t("sched.afterFinish")}>
              <select className="field" value={after} onChange={(e) => setAfter(e.target.value)}>
                {AFTER_FINISH.map((a) => <option key={a} value={a}>{t(`sched.after.${a}` as MessageKey)}</option>)}
              </select>
            </Field>
          </div>
          <div className="text-xs text-muted">{t("sched.files")}: {files.length}</div>
          <ul className="mt-1 max-h-24 overflow-auto text-xs">{files.map((d) => <li key={d.id} className="truncate">{d.fileName}</li>)}</ul>
          {error && <p role="alert" className="mt-2 text-xs text-bad">{t("sched.invalid")}</p>}
        </div>
      </div>
    </Modal>
  );
}
