import { afterEach, describe, expect, it } from "vitest";
import { catalogs, getLang, setLang, translate } from "./index";
import { en } from "./en";

const placeholders = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort().join(",");

describe("i18n", () => {
  afterEach(() => setLang("en"));

  it("every language has exactly the English keys, non-empty, with the same placeholders", () => {
    for (const [lang, cat] of Object.entries(catalogs)) {
      expect(Object.keys(cat).sort(), lang).toEqual(Object.keys(en).sort());
      for (const k of Object.keys(en) as (keyof typeof en)[]) {
        expect(cat[k].trim(), `${lang}:${k}`).not.toBe("");
        expect(placeholders(cat[k]), `${lang}:${k}`).toBe(placeholders(en[k]));
      }
    }
  });
  it("translates and interpolates", () => {
    expect(translate("en", "toolbar.add")).toBe("Add URL");
    expect(translate("bn", "toolbar.add")).not.toBe("Add URL");
    expect(translate("en", "status.bar", { count: 3, active: 1 })).toBe("3 downloads, 1 active");
    expect(translate("bn", "status.bar", { count: 3, active: 1 })).toContain("3");
  });
  it("keeps unknown placeholders and the weekday list has 7 names", () => {
    expect(translate("en", "status.bar", { count: 1 })).toContain("{active}");
    for (const l of ["en", "bn"] as const) expect(translate(l, "sched.dayNames").split(",")).toHaveLength(7);
  });
  it("switching language updates the document", () => {
    setLang("bn");
    expect(getLang()).toBe("bn");
    expect(document.documentElement.lang).toBe("bn");
    expect(document.documentElement.dir).toBe("ltr");
  });
});
