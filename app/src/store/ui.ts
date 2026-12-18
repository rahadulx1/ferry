import { create } from "zustand";
import type { SortState, TreeNode } from "../lib/filter";

export type DialogState =
  | null
  | { kind: "add"; url?: string }
  | { kind: "options" }
  | { kind: "scheduler" }
  | { kind: "grabber" }
  | { kind: "progress"; id: number }
  | { kind: "complete"; id: number }
  | { kind: "properties"; id: number };

interface UiState {
  node: TreeNode;
  search: string;
  sort: SortState | null;
  selection: number[];
  anchor: number | null;
  dialog: DialogState;
  setNode(n: TreeNode): void;
  setSearch(s: string): void;
  toggleSort(key: SortState["key"]): void;
  select(ids: number[], anchor?: number | null): void;
  /** Click semantics: plain = single, ctrl/meta = toggle, shift = range over `visible`. */
  clickRow(id: number, visible: number[], mods: { shift: boolean; toggle: boolean }): void;
  selectAll(visible: number[]): void;
  open(d: Exclude<DialogState, null>): void;
  close(): void;
}

export const useUi = create<UiState>((set, get) => ({
  node: { kind: "all" },
  search: "",
  sort: { key: "lastTry", dir: "desc" },
  selection: [],
  anchor: null,
  dialog: null,
  setNode: (node) => set({ node, selection: [], anchor: null }),
  setSearch: (search) => set({ search }),
  toggleSort: (key) =>
    set((s) => ({
      sort: s.sort?.key === key ? (s.sort.dir === "asc" ? { key, dir: "desc" } : null) : { key, dir: "asc" },
    })),
  select: (selection, anchor = null) => set({ selection, anchor }),
  clickRow(id, visible, { shift, toggle }) {
    const { selection, anchor } = get();
    if (shift && anchor != null) {
      const a = visible.indexOf(anchor);
      const b = visible.indexOf(id);
      if (a >= 0 && b >= 0) {
        const [lo, hi] = a < b ? [a, b] : [b, a];
        set({ selection: visible.slice(lo, hi + 1) });
        return;
      }
    }
    if (toggle) {
      set({ selection: selection.includes(id) ? selection.filter((x) => x !== id) : [...selection, id], anchor: id });
      return;
    }
    set({ selection: [id], anchor: id });
  },
  selectAll: (visible) => set({ selection: visible }),
  open: (dialog) => set({ dialog }),
  close: () => set({ dialog: null }),
}));
