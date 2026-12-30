// @vitest-environment happy-dom

import { beforeEach, describe, expect, it } from "vitest";
import { applyPrefs, chromeColor, getPref, resolvedPalette, resolvedTheme, setPref } from "@/lib/prefs";

describe("palette prefs", () => {
  beforeEach(() => {
    localStorage.clear();
    document.documentElement.removeAttribute("data-theme");
    document.documentElement.removeAttribute("data-theme-pref");
    document.documentElement.removeAttribute("data-palette");
    document.head.innerHTML = '<meta name="theme-color" content="#faf8f5">';
  });

  it("keeps stored light, dark, and system and defaults palette to paper", () => {
    localStorage.setItem("libra:theme", "system");
    expect(getPref("theme")).toBe("system");
    expect(getPref("palette")).toBe("paper");
    expect(resolvedPalette()).toBe("paper");
  });

  it("falls unknown palette values back to paper", () => {
    localStorage.setItem("libra:palette", "neon");
    expect(getPref("palette")).toBe("paper");
  });

  it("applies github palette without folding it into theme", () => {
    setPref("theme", "dark");
    setPref("palette", "github");
    expect(localStorage.getItem("libra:theme")).toBe("dark");
    expect(localStorage.getItem("libra:palette")).toBe("github");
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.documentElement.dataset.themePref).toBe("dark");
    expect(document.documentElement.dataset.palette).toBe("github");
    expect(resolvedTheme()).toBe("dark");
    expect(chromeColor()).toBe("#0d1117");
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe("#0d1117");
  });

  it("uses paper chrome when palette is paper", () => {
    applyPrefs();
    expect(chromeColor()).toBe("#faf8f5");
    setPref("theme", "dark");
    expect(chromeColor()).toBe("#2a2724");
    setPref("palette", "github");
    setPref("theme", "light");
    expect(chromeColor()).toBe("#ffffff");
  });
});
