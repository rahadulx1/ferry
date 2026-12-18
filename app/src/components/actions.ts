import { getApi } from "../api";
import type { Download } from "../api/types";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";

const items = () => Object.values(useDownloads.getState().items);
const selected = (): Download[] => {
  const sel = new Set(useUi.getState().selection);
  return items().filter((d) => sel.has(d.id));
};

/** Pure policy: what pressing Space does to a selection. */
export function togglePlan(sel: Download[]): { resume: number[]; pause: number[] } {
  const running = sel.filter((d) => d.status === "downloading" || d.status === "queued");
  if (running.length > 0) return { resume: [], pause: running.map((d) => d.id) };
  return { resume: sel.filter((d) => d.status === "paused" || d.status === "failed").map((d) => d.id), pause: [] };
}

export const actions = {
  addUrl: (url?: string) => useUi.getState().open({ kind: "add", url }),
  async resume() {
    await Promise.all(selected().filter((d) => d.status !== "completed" && d.status !== "downloading").map((d) => getApi().resume(d.id)));
  },
  async stop() {
    await Promise.all(selected().filter((d) => d.status === "downloading" || d.status === "queued").map((d) => getApi().pause(d.id)));
  },
  stopAll: () => getApi().pauseAll(),
  async togglePause() {
    const plan = togglePlan(selected());
    await Promise.all([...plan.pause.map((id) => getApi().pause(id)), ...plan.resume.map((id) => getApi().resume(id))]);
  },
  async remove(deleteFiles = false) {
    const ids = selected().map((d) => d.id);
    await Promise.all(ids.map((id) => getApi().remove(id, deleteFiles)));
    useUi.getState().select([]);
  },
  async startQueue(queueId: number) {
    await Promise.all(
      items().filter((d) => d.queueId === queueId && (d.status === "paused" || d.status === "queued")).map((d) => getApi().resume(d.id)),
    );
  },
  async stopQueue(queueId: number) {
    await Promise.all(
      items().filter((d) => d.queueId === queueId && (d.status === "downloading" || d.status === "queued")).map((d) => getApi().pause(d.id)),
    );
  },
  openFile: (d: Download) => getApi().openPath(d.savePath),
  openFolder(d: Download) {
    const i = Math.max(d.savePath.lastIndexOf("/"), d.savePath.lastIndexOf("\\"));
    return getApi().openPath(i > 0 ? d.savePath.slice(0, i) : d.savePath);
  },
  async toggleLimiter() {
    const st = useDownloads.getState();
    const on = !st.limiterOn;
    const configured = st.settings?.speedLimit ?? 0;
    await getApi().setSpeedLimit(on ? (configured > 0 ? configured : 1024 * 1024) : 0);
    st.setLimiter(on);
  },
};
