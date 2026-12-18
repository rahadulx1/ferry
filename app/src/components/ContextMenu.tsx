import { useEffect } from "react";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { useT, type MessageKey } from "../i18n";
import { actions } from "./actions";

export function ContextMenu({ x, y, onClose }: { x: number; y: number; onClose(): void }) {
  const { t } = useT();
  const items = useDownloads((s) => s.items);
  const selection = useUi((s) => s.selection);
  const open = useUi((s) => s.open);
  const sel = selection.map((id) => items[id]).filter(Boolean);
  const one = sel.length === 1 ? sel[0] : undefined;

  useEffect(() => {
    const close = () => onClose();
    window.addEventListener("click", close);
    window.addEventListener("blur", close);
    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("blur", close);
    };
  }, [onClose]);

  const entries: { label: MessageKey; show: boolean; run(): void }[] = [
    { label: "ctx.open", show: one?.status === "completed", run: () => one && void actions.openFile(one) },
    { label: "ctx.openFolder", show: !!one, run: () => one && void actions.openFolder(one) },
    { label: "ctx.resume", show: sel.some((d) => d.status === "paused" || d.status === "failed" || d.status === "queued"), run: () => void actions.resume() },
    { label: "ctx.stop", show: sel.some((d) => d.status === "downloading" || d.status === "queued"), run: () => void actions.stop() },
    { label: "ctx.copyUrl", show: !!one, run: () => one && void navigator.clipboard?.writeText(one.url) },
    { label: "ctx.properties", show: !!one, run: () => one && open({ kind: "properties", id: one.id }) },
    { label: "ctx.delete", show: sel.length > 0, run: () => void actions.remove() },
  ];

  return (
    <ul role="menu" className="fixed z-50 min-w-40 rounded-md border border-line bg-raised py-1 shadow-lg" style={{ left: x, top: y }}>
      {entries.filter((e) => e.show).map((e) => (
        <li key={e.label} role="none">
          <button role="menuitem" className="block w-full px-3 py-1 text-start hover:bg-sel" onClick={() => { e.run(); onClose(); }}>
            {t(e.label)}
          </button>
        </li>
      ))}
    </ul>
  );
}
