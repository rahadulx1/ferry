import { useMemo } from "react";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { countFor, nodeKey, type TreeNode } from "../lib/filter";
import { useT, type MessageKey } from "../i18n";
import { Icon, type IconName } from "./icons";

function Row(props: { node: TreeNode; icon: IconName; label: string; count: number; depth?: number }) {
  const cur = useUi((s) => s.node);
  const setNode = useUi((s) => s.setNode);
  const active = nodeKey(cur) === nodeKey(props.node);
  return (
    <button
      role="treeitem"
      aria-selected={active}
      onClick={() => setNode(props.node)}
      style={{ paddingInlineStart: 8 + (props.depth ?? 0) * 14 }}
      className={`flex w-full items-center gap-2 rounded py-1 pe-2 text-start ${active ? "bg-sel font-medium" : "hover:bg-raised"}`}
    >
      <Icon name={props.icon} size={15} />
      <span className="flex-1 truncate">{props.label}</span>
      <span className="text-xs text-muted">{props.count}</span>
    </button>
  );
}

export function CategoryTree() {
  const { t } = useT();
  const items = useDownloads((s) => s.items);
  const categories = useDownloads((s) => s.categories);
  const queues = useDownloads((s) => s.queues);
  const extra = useDownloads((s) => s.prefs.extraExtensions);
  const list = useMemo(() => Object.values(items), [items]);
  const c = (n: TreeNode) => countFor(list, n, categories, extra);
  const label = (k: MessageKey) => t(k);

  return (
    <nav role="tree" aria-label="Categories" className="w-52 shrink-0 overflow-auto border-e border-line bg-panel p-1.5">
      <Row node={{ kind: "all" }} icon="all" label={label("tree.all")} count={list.length} />
      <Row node={{ kind: "unfinished" }} icon="unfinished" label={label("tree.unfinished")} count={c({ kind: "unfinished" })} />
      <Row node={{ kind: "finished" }} icon="finished" label={label("tree.finished")} count={c({ kind: "finished" })} />
      <div className="mt-3 px-2 text-[11px] uppercase tracking-wide text-muted">{label("tree.queues")}</div>
      {queues.map((q) => (
        <Row key={q.id} node={{ kind: "queue", id: q.id }} icon="queue" label={q.name} count={c({ kind: "queue", id: q.id })} depth={1} />
      ))}
      <div className="mt-3 px-2 text-[11px] uppercase tracking-wide text-muted">{label("tree.categories")}</div>
      {categories.map((cat) => (
        <Row key={cat.id} node={{ kind: "category", id: cat.id }} icon="folder" label={cat.name} count={c({ kind: "category", id: cat.id })} depth={1} />
      ))}
    </nav>
  );
}
