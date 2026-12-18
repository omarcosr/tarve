import { describe, expect, test } from "bun:test";
import { normalizeHotkey } from "./hotkeys";

describe("hotkeys", () => {
  test("normalizes aliases and modifier ordering", () => {
    expect(normalizeHotkey("shift+control+s")).toBe("Ctrl+Shift+S");
    expect(normalizeHotkey("cmd+option+f2")).toBe("Alt+Meta+F2");
    expect(normalizeHotkey("esc")).toBe("Escape");
    expect(() => normalizeHotkey("ctrl++")).toThrow(TypeError);
  });

  test("a key is in upper case as native names it, whatever the host's locale", () => {
    // ß and ᾳ have no one-character upper case: their keys keep their own names.
    expect(normalizeHotkey("ctrl+ß")).toBe("Ctrl+ß");
    expect(normalizeHotkey("ctrl+ᾳ")).toBe("Ctrl+ᾳ");
    expect(normalizeHotkey("ctrl+д")).toBe("Ctrl+Д");
    const { toLocaleUpperCase, toLocaleLowerCase } = String.prototype;
    // A Turkish host: its upper case of i is İ, its lower case of I is ı.
    String.prototype.toLocaleUpperCase = function (this: string, locales?: string | string[]) {
      return toLocaleUpperCase.call(this, locales ?? "tr-TR");
    } as typeof toLocaleUpperCase;
    String.prototype.toLocaleLowerCase = function (this: string, locales?: string | string[]) {
      return toLocaleLowerCase.call(this, locales ?? "tr-TR");
    } as typeof toLocaleLowerCase;
    try {
      expect(normalizeHotkey("ctrl+i")).toBe("Ctrl+I");
      expect(normalizeHotkey("WIN+INSERT")).toBe("Meta+Insert");
    } finally {
      String.prototype.toLocaleUpperCase = toLocaleUpperCase;
      String.prototype.toLocaleLowerCase = toLocaleLowerCase;
    }
  });

  test("rejects ambiguous or modifier-only shortcuts", () => {
    expect(() => normalizeHotkey("Ctrl+Ctrl+S")).toThrow(TypeError);
    expect(() => normalizeHotkey("Ctrl")).toThrow(TypeError);
    expect(() => normalizeHotkey("Ctrl+Save")).toThrow(TypeError);
  });
});
