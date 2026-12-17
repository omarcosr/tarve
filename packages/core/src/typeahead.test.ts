import { describe, expect, test } from "bun:test";
import { foldName, typeAheadFind, typeAheadMatch, typeAheadNames } from "./typeahead";

const names = ["Apple", "Émile", "banana", "Eel", "eagle", "Cherry"];
const match = (query: string, from: number, label = (index: number): string | undefined => names[index]) => typeAheadMatch(query, names.length, label, from);

describe("typeAheadMatch", () => {
  test("finds the next item the string starts, ignoring case and diacritics", () => {
    expect(match("b", -1)).toBe(2);
    expect(match("EMI", -1)).toBe(1);
    expect(match("ÉEL", 0)).toBe(3);
    expect(match("x", 0)).toBe(-1);
  });

  test("one character, typed once or over and over, cycles through the items it starts, wrapping", () => {
    expect(match("e", 1)).toBe(3);
    expect(match("ee", 3)).toBe(4);
    expect(match("eee", 4)).toBe(1);
  });

  test("a longer string keeps the item it still names, else moves on and wraps", () => {
    expect(match("ea", 4)).toBe(4);
    expect(match("ch", 4)).toBe(5);
    expect(match("ap", 5)).toBe(0);
  });

  test("items without a name (disabled) are skipped", () => {
    expect(match("e", 0, index => index === 1 ? undefined : names[index])).toBe(3);
    expect(typeAheadMatch("a", 0, () => "a")).toBe(-1);
  });

  test("final sigma and sigma are one letter, decomposed Hangul is the syllable, and Turkish lowercases I as ı", () => {
    expect(foldName("ΟΔΟΣ")).toBe(foldName("οδοσ"));
    expect(foldName("\u1100\u1161")).toBe("가");
    expect(foldName("Istanbul", "tr")).toBe("ıstanbul");
    expect(foldName("İzmir", "tr")).toBe("izmir");
  });

  test("names kept for a list match as names folded on each key do", () => {
    const list = ["Émile", "ΟΔΟΣ", "\u1100\u1161\u11a8", "item", "Ǆemal", "ŉ", "\u212bngstrom"];
    const kept = typeAheadNames(list, undefined, index => list[index]);
    for (const query of ["e", "émi", "emilia", "οδοσ", "οδος", "각", "가", "ᄀ", "it", "ITEM", "dž", "ʼn", "å", "an"]) {
      for (let from = -1; from < list.length; from++) {
        expect(typeAheadFind(query, list.length, kept, from)).toBe(typeAheadMatch(query, list.length, index => list[index], from));
      }
    }
    expect(typeAheadFind("οδοσ", list.length, kept)).toBe(1);
    expect(typeAheadFind("각", list.length, kept)).toBe(2);
  });
});
