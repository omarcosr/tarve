// What the <Terminal> view decides on its own: which links a Ctrl+click opens, what a program may
// copy, and what screen readers hear of new output.
import { describe, expect, test } from "bun:test";
import { followLink, newLines, programCopied } from "../src/view";

describe("clipboard", () => {
  test("a program's OSC 52 copy reaches the clipboard only when the app allowed it", () => {
    const written: string[] = [];
    for (const allowed of [undefined, false, true]) programCopied(`copied with ${allowed}`, allowed, text => written.push(text));
    expect(written).toEqual(["copied with true"]);
  });
});

describe("links", () => {
  const click = (uri: string, onLink?: (uri: string) => void) => {
    const opened: string[] = [];
    followLink(uri, onLink, target => opened.push(target));
    return opened;
  };

  test("without onLink only web and mail links open with the system's handler", () => {
    expect(click("https://tarve.dev/docs")).toEqual(["https://tarve.dev/docs"]);
    expect(click("HTTP://example.com")).toEqual(["HTTP://example.com"]);
    expect(click("mailto:someone@example.com")).toEqual(["mailto:someone@example.com"]);
    for (const uri of ["file:///etc/passwd", "file://host/C:/Windows/System32/calc.exe", "ssh://host", "javascript:alert(1)", "ms-settings:", "vscode://file/x"]) {
      expect(click(uri)).toEqual([]);
    }
  });

  test("onLink takes every link, file: and other schemes too, and nothing opens by itself", () => {
    const given: string[] = [];
    for (const uri of ["file:///home/u/notes.txt", "https://tarve.dev", "ssh://host"]) {
      expect(click(uri, link => given.push(link))).toEqual([]);
    }
    expect(given).toEqual(["file:///home/u/notes.txt", "https://tarve.dev", "ssh://host"]);
  });
});

describe("new output", () => {
  const rows = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, index) => `line ${from + index}`);

  test("a full screen scrolled by one line announces that line alone", () => {
    expect(newLines(rows(1, 24), rows(2, 25))).toBe("line 25");
    // Three lines of output: three lines.
    expect(newLines(rows(1, 24), rows(4, 27))).toBe("line 25\nline 26\nline 27");
  });

  test("output past a whole screen is all new; a screen scrolled back (vim) brings its top line", () => {
    expect(newLines(rows(1, 24), rows(31, 54))).toBe(rows(31, 54).join("\n"));
    expect(newLines(rows(2, 25), rows(1, 24))).toBe("line 1");
  });

  test("rows that changed in place are heard, blank ones and unchanged screens are not", () => {
    expect(newLines(["$ ls", "", ""], ["$ ls", "a.txt  b.txt", "$"])).toBe("a.txt  b.txt\n$");
    expect(newLines(["$ ls"], ["$ ls"])).toBe("");
    expect(newLines([], ["one", "  ", "two"])).toBe("one\ntwo");
    // A status line rewritten under a screen that scrolled by one.
    expect(newLines([...rows(1, 23), "status 1"], [...rows(2, 23), "line 24", "status 2"])).toBe("line 24\nstatus 2");
  });
});
