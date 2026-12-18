import { useEffect, useMemo, useRef, useState, type DragEvent } from "react";
import { createColumnHelper, flexRender, getCoreRowModel, useReactTable, type ColumnSizingState } from "@tanstack/react-table";
import { useVirtualizer, type Virtualizer } from "@tanstack/react-virtual";
import { ALL_COLUMNS, DEFAULT_COLUMNS, type ColumnId, type Download } from "../api/types";
import { useDownloads } from "../store/downloads";
import { useUi } from "../store/ui";
import { filterDownloads, sortDownloads, type SortKey } from "../lib/filter";
import { etaSeconds, formatDateTime, formatEta, formatSize, formatSpeed, percent } from "../lib/format";
import { useT } from "../i18n";
import { actions } from "./actions";
import { ContextMenu } from "./ContextMenu";
import { Icon } from "./icons";

export const ROW_HEIGHT = 28;
const col = createColumnHelper<Download>();

/**
 * Report the scroll element size; when the environment has no layout (jsdom) fall back to
 * a fixed viewport so rows still render and can be tested.
 */
function observeRect(instance: Virtualizer<HTMLDivElement, Element>, cb: (r: { width: number; height: number }) => void) {
  const el = instance.scrollElement;
  if (!el) return;
  const report = () => {
    const r = el.getBoundingClientRect();
    cb(r.height > 0 ? { width: r.width, height: r.height } : { width: 900, height: 600 });
  };
  report();
  if (typeof ResizeObserver === "undefined") return;
  const ro = new ResizeObserver(report);
  ro.observe(el);
  return () => ro.disconnect();
}

export function DownloadList() {
  const { t, lang } = useT();
  const items = useDownloads((s) => s.items);
  const categories = useDownloads((s) => s.categories);
  const extra = useDownloads((s) => s.prefs.extraExtensions);
  const node = useUi((s) => s.node);
  const search = useUi((s) => s.search);
  const sort = useUi((s) => s.sort);
  const selection = useUi((s) => s.selection);
  const toggleSort = useUi((s) => s.toggleSort);
  const prefs = useDownloads((s) => s.prefs);
  const setPrefs = useDownloads((s) => s.setPrefs);
  const [colMenu, setColMenu] = useState<{ x: number; y: number } | null>(null);
  const clickRow = useUi((s) => s.clickRow);
  const open = useUi((s) => s.open);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [dragging, setDragging] = useState(false);

  const rows = useMemo(
    () => sortDownloads(filterDownloads(Object.values(items), node, search, categories, extra), sort),
    [items, node, search, categories, extra, sort],
  );
  const ids = useMemo(() => rows.map((r) => r.id), [rows]);
  const selected = useMemo(() => new Set(selection), [selection]);

  const allColumns = useMemo(
    () => [
      col.accessor("fileName", {
        id: "fileName",
        header: () => t("col.fileName"),
        size: 300,
        cell: (c) => (
          <span className="flex items-center gap-1.5 truncate">
            <Icon name="file" size={14} />
            <span className="truncate">{c.getValue()}</span>
          </span>
        ),
      }),
      col.accessor("size", { id: "size", header: () => t("col.size"), size: 90, cell: (c) => formatSize(c.getValue(), lang) }),
      col.accessor("downloaded", { id: "downloaded", header: () => t("col.downloaded"), size: 100, cell: (c) => formatSize(c.getValue(), lang) }),
      col.display({
        id: "status",
        header: () => t("col.status"),
        size: 180,
        cell: (c) => {
          const d = c.row.original;
          const p = percent(d.size, d.downloaded);
          const waiting = d.status === "downloading" && d.connections === 0 && d.speedBps === 0;
          const label = waiting ? t("status.waiting") : t(`status.${d.status}` as const);
          const partial = d.status === "downloading" || d.status === "paused";
          return (
            <span className={`flex items-center gap-2 ${d.status === "failed" ? "text-bad" : d.status === "completed" ? "text-ok" : waiting ? "text-muted" : ""}`} title={d.error ?? undefined}>
              <span className="truncate">{partial ? `${label} ${p.toFixed(0)}%` : label}</span>
              {partial && (
                <span className="h-1.5 w-10 shrink-0 overflow-hidden rounded bg-line">
                  <span className="block h-full bg-accent" style={{ width: `${p}%` }} />
                </span>
              )}
            </span>
          );
        },
      }),
      col.display({
        id: "timeLeft",
        header: () => t("col.timeLeft"),
        size: 90,
        cell: (c) => {
          const d = c.row.original;
          return d.status === "downloading" ? formatEta(etaSeconds(d.size, d.downloaded, d.speedBps)) : "";
        },
      }),
      col.accessor("speedBps", { id: "speed", header: () => t("col.speed"), size: 100, cell: (c) => formatSpeed(c.getValue(), lang) }),
      col.display({
        id: "connections",
        header: () => t("col.connections"),
        size: 90,
        cell: (c) => (c.row.original.status === "downloading" ? String(c.row.original.connections ?? "") : ""),
      }),
      col.accessor("createdAt", { id: "added", header: () => t("col.added"), size: 140, cell: (c) => formatDateTime(c.getValue() * 1000, lang) }),
      col.accessor("finishedAt", {
        id: "finished",
        header: () => t("col.finished"),
        size: 140,
        cell: (c) => {
          const v = c.getValue();
          return v == null ? "" : formatDateTime(v * 1000, lang);
        },
      }),
      col.accessor("lastTry", { id: "lastTry", header: () => t("col.lastTry"), size: 130, cell: (c) => formatDateTime(c.getValue(), lang) }),
      col.accessor("savePath", { id: "saveTo", header: () => t("col.saveTo"), size: 220, cell: (c) => <span title={c.getValue()}>{c.getValue()}</span> }),
      col.accessor("url", { id: "url", header: () => t("col.url"), size: 260, cell: (c) => <span title={c.getValue()}>{c.getValue()}</span> }),
      col.accessor("description", { id: "description", header: () => t("col.description"), size: 200, cell: (c) => c.getValue() }),
    ],
    [t, lang],
  );
  const visible = useMemo(() => new Set<string>(prefs.columns), [prefs.columns]);
  const columns = useMemo(() => allColumns.filter((c) => visible.has(c.id as string)), [allColumns, visible]);

  // column widths: live while dragging, saved shortly after the drag stops
  const [sizing, setSizing] = useState<ColumnSizingState>(prefs.columnWidths);
  useEffect(() => setSizing(prefs.columnWidths), [prefs.columnWidths]);
  const sizingRef = useRef(sizing);
  sizingRef.current = sizing;
  useEffect(() => {
    if (sizing === prefs.columnWidths) return;
    const h = setTimeout(() => {
      const p = useDownloads.getState().prefs;
      void setPrefs({ ...p, columnWidths: sizingRef.current });
    }, 400);
    return () => clearTimeout(h);
  }, [sizing, prefs.columnWidths, setPrefs]);

  const sortBy = (key: SortKey) => {
    toggleSort(key);
    const p = useDownloads.getState().prefs;
    void setPrefs({ ...p, sort: useUi.getState().sort });
  };
  const setColumns = (cols: ColumnId[]) => {
    const p = useDownloads.getState().prefs;
    void setPrefs({ ...p, columns: cols });
  };

  const table = useReactTable({
    data: rows,
    columns,
    getCoreRowModel: getCoreRowModel(),
    getRowId: (r) => String(r.id),
    state: { columnSizing: sizing },
    onColumnSizingChange: setSizing,
    columnResizeMode: "onChange",
    enableColumnResizing: true,
    manualSorting: true,
  });

  const scrollRef = useRef<HTMLDivElement>(null);
  const virt = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
    initialRect: { width: 900, height: 600 },
    observeElementRect: observeRect,
  });
  const tableRows = table.getRowModel().rows;
  const totalWidth = table.getTotalSize();

  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    setDragging(false);
    const text = e.dataTransfer.getData("text/uri-list") || e.dataTransfer.getData("text/plain");
    const url = text.split(/\r?\n/).find((l) => /^(https?|ftp):\/\//i.test(l.trim()));
    if (url) actions.addUrl(url.trim());
  };

  return (
    <section
      className="relative flex min-w-0 flex-1 flex-col"
      aria-label="Downloads"
      onDragOver={(e) => {
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={onDrop}
    >
      <div
        className="overflow-hidden border-b border-line bg-panel"
        onContextMenu={(e) => {
          e.preventDefault();
          setColMenu({ x: e.clientX, y: e.clientY });
        }}
      >
        {table.getHeaderGroups().map((hg) => (
          <div key={hg.id} role="row" className="flex" style={{ width: totalWidth }}>
            {hg.headers.map((h) => {
              const active = sort?.key === (h.column.id as SortKey);
              return (
                <div
                  key={h.id}
                  role="columnheader"
                  aria-sort={active ? (sort?.dir === "asc" ? "ascending" : "descending") : "none"}
                  className="relative flex cursor-pointer items-center truncate px-2 py-1 text-xs font-medium text-muted hover:text-fg"
                  style={{ width: h.getSize() }}
                  onClick={() => sortBy(h.column.id as SortKey)}
                >
                  <span className="truncate">{flexRender(h.column.columnDef.header, h.getContext())}</span>
                  {active && <span aria-hidden="true" className="ms-1">{sort?.dir === "asc" ? "▲" : "▼"}</span>}
                  <div
                    role="separator"
                    onClick={(e) => e.stopPropagation()}
                    onMouseDown={h.getResizeHandler()}
                    onTouchStart={h.getResizeHandler()}
                    className="absolute inset-y-0 end-0 w-1.5 cursor-col-resize hover:bg-accent/50"
                  />
                </div>
              );
            })}
          </div>
        ))}
      </div>

      <div ref={scrollRef} className="flex-1 overflow-auto" data-testid="list-scroll">
        {rows.length === 0 ? (
          <p className="p-6 text-muted">{t("list.empty")}</p>
        ) : (
          <div role="rowgroup" style={{ height: virt.getTotalSize(), width: totalWidth, position: "relative" }}>
            {virt.getVirtualItems().map((v) => {
              const row = tableRows[v.index];
              if (!row) return null;
              const d = row.original;
              const isSel = selected.has(d.id);
              return (
                <div
                  key={row.id}
                  role="row"
                  aria-selected={isSel}
                  data-testid={`row-${d.id}`}
                  className={`absolute start-0 flex items-center border-b border-line/50 ${isSel ? "bg-sel" : "hover:bg-panel"}`}
                  style={{ height: ROW_HEIGHT, width: totalWidth, transform: `translateY(${v.start}px)` }}
                  onClick={(e) => clickRow(d.id, ids, { shift: e.shiftKey, toggle: e.ctrlKey || e.metaKey })}
                  onDoubleClick={() => (d.status === "completed" ? void actions.openFile(d) : open({ kind: "progress", id: d.id }))}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    if (!isSel) clickRow(d.id, ids, { shift: false, toggle: false });
                    setMenu({ x: e.clientX, y: e.clientY });
                  }}
                >
                  {row.getVisibleCells().map((c) => (
                    <div key={c.id} role="cell" className="truncate px-2" style={{ width: c.column.getSize() }}>
                      {flexRender(c.column.columnDef.cell, c.getContext())}
                    </div>
                  ))}
                </div>
              );
            })}
          </div>
        )}
      </div>
      {dragging && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center border-2 border-dashed border-accent bg-accent/10 text-accent">
          {t("list.dropHint")}
        </div>
      )}
      {menu && <ContextMenu x={menu.x} y={menu.y} onClose={() => setMenu(null)} />}
      {colMenu && (
        <ColumnMenu
          x={colMenu.x}
          y={colMenu.y}
          shown={prefs.columns}
          onChange={setColumns}
          onClose={() => setColMenu(null)}
        />
      )}
    </section>
  );
}

/** Header right-click menu: tick the columns to show (IDM style). File name always stays. */
function ColumnMenu({ x, y, shown, onChange, onClose }: { x: number; y: number; shown: ColumnId[]; onChange(c: ColumnId[]): void; onClose(): void }) {
  const { t } = useT();
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const close = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) onClose();
    };
    const esc = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", esc);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", esc);
      window.removeEventListener("blur", onClose);
    };
  }, [onClose]);
  const toggle = (id: ColumnId) =>
    onChange(shown.includes(id) ? shown.filter((c) => c !== id) : ALL_COLUMNS.filter((c) => c === id || shown.includes(c)));
  return (
    <div
      ref={ref}
      role="menu"
      aria-label={t("list.columns")}
      className="fixed z-50 min-w-48 rounded-md border border-line bg-raised py-1 shadow-lg"
      style={{ left: x, top: y }}
    >
      <div className="px-3 py-1 text-xs font-medium text-muted">{t("list.columns")}</div>
      {ALL_COLUMNS.map((id) => (
        <button
          key={id}
          role="menuitemcheckbox"
          aria-checked={shown.includes(id)}
          disabled={id === "fileName"}
          className="flex w-full items-center gap-2 px-3 py-1 text-start hover:bg-sel disabled:opacity-50"
          onClick={() => toggle(id)}
        >
          <span aria-hidden="true" className="w-3">{shown.includes(id) ? "✓" : ""}</span>
          {t(`col.${id}` as const)}
        </button>
      ))}
      <div className="my-1 border-t border-line" />
      <button role="menuitem" className="block w-full px-3 py-1 text-start hover:bg-sel" onClick={() => onChange(DEFAULT_COLUMNS)}>
        {t("list.resetColumns")}
      </button>
    </div>
  );
}
