import { describe, expect, it } from "vitest";
import { matchShortcut, type KeyLike } from "./shortcuts";

const k = (key: string, o: Partial<KeyLike> = {}): KeyLike => ({ key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...o });

describe("matchShortcut", () => {
  it("maps Ctrl/Cmd+N, Space and Delete", () => {
    expect(matchShortcut(k("n", { ctrlKey: true }))).toBe("addUrl");
    expect(matchShortcut(k("N", { metaKey: true }))).toBe("addUrl");
    expect(matchShortcut(k(" "))).toBe("togglePause");
    expect(matchShortcut(k("Delete"))).toBe("remove");
    expect(matchShortcut(k("f", { ctrlKey: true }))).toBe("find");
    expect(matchShortcut(k("a", { ctrlKey: true }))).toBe("selectAll");
  });
  it("ignores unrelated keys and Alt combos", () => {
    expect(matchShortcut(k("x"))).toBeNull();
    expect(matchShortcut(k("n"))).toBeNull();
    expect(matchShortcut(k(" ", { altKey: true }))).toBeNull();
  });
  it("does not steal plain keys while typing in a field", () => {
    const input = document.createElement("input");
    expect(matchShortcut(k(" ", { target: input }))).toBeNull();
    expect(matchShortcut(k("Delete", { target: input }))).toBeNull();
    expect(matchShortcut(k("a", { ctrlKey: true, target: input }))).toBeNull();
    expect(matchShortcut(k("n", { ctrlKey: true, target: input }))).toBe("addUrl");
  });
  it("only Escape works while a dialog is open", () => {
    expect(matchShortcut(k("n", { ctrlKey: true }), { modalOpen: true })).toBeNull();
    expect(matchShortcut(k(" "), { modalOpen: true })).toBeNull();
    expect(matchShortcut(k("Escape"), { modalOpen: true })).toBe("escape");
  });
});
