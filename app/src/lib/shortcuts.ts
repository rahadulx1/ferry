export type ShortcutAction = "addUrl" | "togglePause" | "remove" | "selectAll" | "find" | "options" | "escape";

export interface KeyLike {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  target?: EventTarget | null;
}

function isTextTarget(t: EventTarget | null | undefined): boolean {
  const el = t as HTMLElement | null | undefined;
  if (!el || !el.tagName) return false;
  return el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT" || el.isContentEditable === true;
}

/**
 * Map a key event to an action. Pure, so it is unit-tested without a DOM.
 * `modalOpen` suppresses everything except Escape; typing in a field suppresses plain keys.
 */
export function matchShortcut(e: KeyLike, opts: { modalOpen?: boolean } = {}): ShortcutAction | null {
  if (e.key === "Escape") return "escape";
  if (opts.modalOpen) return null;
  const mod = e.ctrlKey || e.metaKey;
  const k = e.key.toLowerCase();
  if (mod && !e.altKey) {
    if (k === "n") return "addUrl";
    if (k === "f") return "find";
    if (k === ",") return "options";
    if (k === "a" && !isTextTarget(e.target)) return "selectAll";
    return null;
  }
  if (e.altKey || isTextTarget(e.target)) return null;
  if (e.key === " " || e.key === "Spacebar") return "togglePause";
  if (e.key === "Delete") return "remove";
  return null;
}
