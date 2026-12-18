import { create } from "zustand";
import { DEFAULT_SORT } from "../api/types";
import { firstDir, type SortState, type TreeNode } from "../lib/filter";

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
  sort: SortState;
  selection: number[];
  anchor: number | null;
  dialog: DialogState;
  setNode(n: TreeNode): void;
  setSearch(s: string): void;
  /** Same column flips the direction; a new column starts in its natural direction. */
  toggleSort(key: SortState["key"]): void;
  setSort(s: SortState): void;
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
  sort: DEFAULT_SORT,
  selection: [],
  anchor: null,
  dialog: null,
  setNode: (node) => set({ node, selection: [], anchor: null }),
  setSearch: (search) => set({ search }),
  toggleSort: (key) =>
    set((s) => ({
      sort: s.sort.key === key ? { key, dir: s.sort.dir === "asc" ? "desc" : "asc" } : { key, dir: firstDir(key) },
    })),
  setSort: (sort) => set({ sort }),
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
