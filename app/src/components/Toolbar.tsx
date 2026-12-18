import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { useT, type MessageKey } from "../i18n";
import { Icon, Logo, type IconName } from "./icons";
import { actions } from "./actions";

interface Item {
  id: string;
  icon: IconName;
  label: MessageKey;
  onClick(): void;
  disabled?: boolean;
}

export function Toolbar() {
  const { t } = useT();
  const open = useUi((s) => s.open);
  const node = useUi((s) => s.node);
  const selection = useUi((s) => s.selection);
  const search = useUi((s) => s.search);
  const setSearch = useUi((s) => s.setSearch);
  const hasSel = selection.length > 0;
  const queues = useDownloads((s) => s.queues);
  const queueId = node.kind === "queue" ? node.id : (queues[0]?.id ?? 1);

  const items: Item[] = [
    { id: "add", icon: "add", label: "toolbar.add", onClick: () => actions.addUrl() },
    { id: "resume", icon: "resume", label: "toolbar.resume", onClick: () => void actions.resume(), disabled: !hasSel },
    { id: "stop", icon: "stop", label: "toolbar.stop", onClick: () => void actions.stop(), disabled: !hasSel },
    { id: "stopAll", icon: "stopAll", label: "toolbar.stopAll", onClick: () => void actions.stopAll() },
    { id: "delete", icon: "delete", label: "toolbar.delete", onClick: () => void actions.remove(), disabled: !hasSel },
    { id: "options", icon: "options", label: "toolbar.options", onClick: () => open({ kind: "options" }) },
    { id: "scheduler", icon: "scheduler", label: "toolbar.scheduler", onClick: () => open({ kind: "scheduler" }) },
    { id: "startQueue", icon: "startQueue", label: "toolbar.startQueue", onClick: () => void actions.startQueue(queueId) },
    { id: "stopQueue", icon: "stopQueue", label: "toolbar.stopQueue", onClick: () => void actions.stopQueue(queueId) },
    { id: "grabber", icon: "grabber", label: "toolbar.grabber", onClick: () => open({ kind: "grabber" }) },
  ];

  return (
    <header className="flex items-center gap-1 border-b border-line bg-panel px-2 py-1" role="toolbar" aria-label="Toolbar">
      <div className="me-2 flex items-center gap-1.5 pe-2 font-semibold">
        <Logo />
        <span className="hidden md:inline">{t("app.name")}</span>
      </div>
      {items.map((i) => (
        <button
          key={i.id}
          disabled={i.disabled}
          onClick={i.onClick}
          title={t(i.label)}
          className="flex min-w-[52px] flex-col items-center gap-0.5 rounded px-1.5 py-1 text-[11px] hover:bg-raised disabled:opacity-40"
        >
          <Icon name={i.icon} />
          <span>{t(i.label)}</span>
        </button>
      ))}
      <div className="ms-auto flex items-center">
        <input
          id="search-box"
          type="search"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder={t("search.placeholder")}
          aria-label={t("search.placeholder")}
          className="field w-48"
        />
      </div>
    </header>
  );
}
