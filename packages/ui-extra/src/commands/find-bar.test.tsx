import { afterEach, describe, expect, test } from "bun:test";
import { Column, Text, Window, createRef } from "@tarve/core";
import { cleanup, render, type RenderResult } from "@tarve/test";
import { FindBar, createListFindProvider, createTextFindProvider, findMatches, replaceMatches, type FindBarHandle, type FindProvider, type FindQuery, type FindStatus } from "../index";

afterEach(cleanup);

const query = (text: string, options: Partial<FindQuery> = {}): FindQuery => ({ text, caseSensitive: false, wholeWord: false, regex: false, ...options });
const status = (view: RenderResult) => view.element("find-status")!.node.text;

describe("findMatches / replaceMatches", () => {
  test("literal, case, whole word and regular expression matches in UTF-16 offsets", () => {
    const text = "Cat cat catalog 🐱cat";
    expect(findMatches(text, query("cat")).matches.map(match => match.start)).toEqual([0, 4, 8, 18]);
    expect(findMatches(text, query("cat", { caseSensitive: true })).matches.map(match => match.start)).toEqual([4, 8, 18]);
    expect(findMatches(text, query("cat", { wholeWord: true })).matches.map(match => match.start)).toEqual([0, 4, 18]);
    expect(findMatches(text, query("c\\w+g", { regex: true })).matches).toEqual([{ start: 8, end: 15 }]);
    // Empty matches would never end: they are left out.
    expect(findMatches("abc", query("x*", { regex: true })).matches).toEqual([]);
    expect(findMatches("ab", query("(", { regex: true }))).toEqual({ matches: [], error: "Invalid regular expression" });
    expect(findMatches("Ünïcode ÜNÏ", query("\\p{Lu}{3}", { regex: true, caseSensitive: true })).matches).toEqual([{ start: 8, end: 11 }]);
  });

  test("replacement expands groups as String.replace does", () => {
    expect(replaceMatches("a1 b2 c3", query("(\\w)(\\d)", { regex: true }), "$2$1").text).toBe("1a 2b 3c");
    expect(replaceMatches("a1 b2", query("(?<l>\\w)\\d", { regex: true }), "[$<l>|$&|$$]").text).toBe("[a|a1|$] [b|b2|$]");
    expect(replaceMatches("one two one", query("one"), "1", 1)).toEqual({ text: "one two 1", replaced: 1 });
    expect(replaceMatches("x.x", query("."), "$&")).toEqual({ text: "x$&x", replaced: 1 });
  });
});

describe("FindBar", () => {
  function setup(initialText = "The cat sat on the Cat mat. cat!", props: Partial<Parameters<typeof FindBar>[0]> = {}) {
    let text = initialText;
    const selected: number[] = [];
    const provider = createTextFindProvider({ text: () => text, setText: next => { text = next; }, onSelect: (_, index) => selected.push(index) });
    const closed: string[] = [];
    return {
      selected, closed, provider, text: () => text,
      view: render(() => (
        <Column gap={8}>
          <FindBar id="find" provider={provider} onClose={() => closed.push("close")} {...props} />
          <Text id="content" highlight={provider.highlight()}>{text}</Text>
        </Column>
      )),
    };
  }

  test("counts matches, steps with Enter and Shift+Enter, and highlights them in the text", async () => {
    const { view: rendering, selected } = setup();
    const view = await rendering;
    expect(view.getByRole("search", { name: "Find" })).toBeDefined();
    expect((await view.app.inspect()).focused).toBe("find-query");
    const field = view.getByRole("searchbox", { name: "Find" });
    expect(field.node.aria?.describedBy).toEqual(["find-status"]);
    await view.fireEvent.type(field, "cat");
    expect(status(view)).toBe("1 of 3");
    expect(view.element("find-status")!.node.aria?.live).toBe("polite");
    expect(view.element("content")!.node.highlight).toMatchObject({ ranges: [{ start: 4, end: 7 }, { start: 19, end: 22 }, { start: 28, end: 31 }], activeIndex: 0 });
    await view.fireEvent.key("Enter");
    expect(status(view)).toBe("2 of 3");
    await view.fireEvent.key("ShiftEnter");
    await view.fireEvent.key("ShiftEnter");
    expect(status(view)).toBe("3 of 3");
    expect(view.element("content")!.node.highlight?.activeIndex).toBe(2);
    await view.fireEvent.click(view.getByRole("button", { name: "Next match" }));
    expect(status(view)).toBe("1 of 3");
    expect(selected).toEqual([0, 1, 0, 2, 0]);
  });

  test("case, whole word and regular expression are toggle buttons", async () => {
    const view = await setup("cat Cat catalog").view;
    await view.fireEvent.type("find-query", "cat");
    expect(status(view)).toBe("1 of 3");
    const matchCase = view.getByRole("button", { name: "Match case" });
    await view.fireEvent.click(matchCase);
    expect(matchCase.pressed).toBe(true);
    expect(status(view)).toBe("1 of 2");
    await view.fireEvent.click(view.getByRole("button", { name: "Match whole word" }));
    expect(status(view)).toBe("1 of 1");
    await view.fireEvent.click(view.getByRole("button", { name: "Use regular expression" }));
    await view.fireEvent.type("find-query", "[", { clear: true });
    expect(view.getByRole("alert").name).toBe("Invalid regular expression");
    expect(view.getByRole("button", { name: "Next match" }).disabled).toBe(true);
    await view.fireEvent.type("find-query", "c.t", { clear: true });
    expect(status(view)).toBe("1 of 1");
    await view.fireEvent.clear("find-query");
    expect(status(view)).toBe("");
    expect(view.element("content")!.node.highlight).toBeUndefined();
  });

  test("replaces the current match with Enter and all of them with Ctrl+Enter", async () => {
    const { view: rendering, text } = setup("cat cat cat");
    const view = await rendering;
    const toggle = view.getByRole("button", { name: "Toggle replace" });
    expect(toggle.expanded).toBe(false);
    await view.fireEvent.click(toggle);
    expect(toggle.expanded).toBe(true);
    await view.fireEvent.type("find-query", "cat");
    await view.fireEvent.type(view.getByRole("searchbox", { name: "Replace" }), "dog");
    await view.fireEvent.key("Enter");
    expect(text()).toBe("dog cat cat");
    expect(status(view)).toBe("Replaced 1 match");
    await view.fireEvent.click("find-replace-one");
    expect(text()).toBe("dog dog cat");
    await view.fireEvent.key("ModEnter", "find-replace");
    expect(text()).toBe("dog dog dog");
    await view.fireEvent.type("find-query", "dog", { clear: true });
    await view.fireEvent.type("find-replace", "cow", { clear: true });
    await view.fireEvent.click(view.getByRole("button", { name: "Replace all" }));
    expect(text()).toBe("cow cow cow");
    expect(status(view)).toBe("Replaced 3 matches");
  });

  test("a replace's note outlives the search again the content's new revision brings", async () => {
    let text = "cat cat cat";
    let version = 0;
    const provider = createTextFindProvider({ text: () => text, setText: next => { text = next; version++; } });
    const view = await render(() => (
      <Column>
        <FindBar id="find" provider={provider} revision={version} defaultShowReplace />
        <Text id="content" highlight={provider.highlight()}>{text}</Text>
      </Column>
    ));
    await view.fireEvent.type("find-query", "cat");
    await view.fireEvent.type("find-replace", "dogs");
    await view.fireEvent.key("Enter", "find-replace");
    await view.settle();
    expect(text).toBe("dogs cat cat");
    expect(status(view)).toBe("Replaced 1 match");
    expect(view.element("content")!.node.highlight).toMatchObject({ ranges: [{ start: 5, end: 8 }, { start: 9, end: 12 }] });
    await view.fireEvent.key("ModEnter", "find-replace");
    await view.settle();
    expect(text).toBe("dogs dogs dogs");
    expect(status(view)).toBe("Replaced 2 matches");
    // A new search says what it found.
    await view.fireEvent.type("find-query", "dogs", { clear: true });
    expect(status(view)).toBe("1 of 3");
  });

  test("a replace's note goes at the user's next change to the search or the replacement", async () => {
    let text = "cat cat";
    const provider = createTextFindProvider({ text: () => text, setText: next => { text = next; } });
    // A revision a replace of the same length leaves as it was: no search again takes the note.
    const view = await render(() => <FindBar id="find" provider={provider} revision={text.length} defaultShowReplace />);
    await view.fireEvent.type("find-query", "cat");
    await view.fireEvent.type("find-replace", "dog");
    await view.fireEvent.key("Enter", "find-replace");
    expect(status(view)).toBe("Replaced 1 match");
    // The app changes the content; the user goes on typing a replacement.
    text = "cat cat cat";
    await view.fireEvent.type("find-replace", "s");
    expect(status(view)).toBe("1 of 3");
    await view.fireEvent.key("Enter", "find-replace");
    expect(status(view)).toBe("Replaced 1 match");
    await view.fireEvent.click("find-caseSensitive");
    expect(status(view)).toBe("1 of 2");
  });

  test("a provider that throws gives its error as the status", async () => {
    const errors: unknown[] = [];
    const provider: FindProvider = {
      find: ({ text }) => {
        if (text.includes("(")) throw new Error("Unterminated group");
        return { count: 1 };
      },
      select() {},
    };
    const view = await render(<FindBar id="find" provider={provider} />, { onError: event => errors.push(event.error) });
    await view.fireEvent.type("find-query", "(");
    await view.settle();
    expect(view.getByRole("alert").name).toBe("Unterminated group");
    expect(errors).toEqual([]);
    await view.fireEvent.type("find-query", "a", { clear: true });
    expect(status(view)).toBe("1 of 1");
  });

  test("right to left, the replace field starts past the toggle, on the right", async () => {
    const edges = async (direction: "ltr" | "rtl") => {
      const provider = createTextFindProvider({ text: () => "abc", setText: () => {} });
      const view = await render(
        <Window width={640} height={200}><Column style={{ textDirection: direction, width: 500 }}><FindBar id="find" provider={provider} defaultShowReplace autoFocus={false} /></Column></Window>,
      );
      const [toggle, query, replace] = await Promise.all(["find-toggle-replace", "find-query", "find-replace"].map(async id => (await view.box(id))!));
      return { toggle: toggle!, query: query!, replace: replace! };
    };
    const ltr = await edges("ltr");
    expect(ltr.replace.x).toBeGreaterThanOrEqual(ltr.toggle.x + ltr.toggle.width);
    const rtl = await edges("rtl");
    expect(rtl.query.x + rtl.query.width).toBeLessThanOrEqual(rtl.toggle.x);
    expect(rtl.replace.x + rtl.replace.width).toBeLessThanOrEqual(rtl.toggle.x);
  });

  test("Escape and the close button close it; a provider without replace has no replace row", async () => {
    const provider = createTextFindProvider({ text: () => "abc" });
    const closed: string[] = [];
    const view = await render(<FindBar id="find" provider={provider} onClose={() => closed.push("close")} />);
    expect(view.queryByRole("button", { name: "Toggle replace" })).toBeNull();
    await view.fireEvent.key("Escape", "find-query");
    await view.fireEvent.click(view.getByRole("button", { name: "Close" }));
    expect(closed).toEqual(["close", "close"]);
  });

  test("controlled query and a handle for the app's own shortcuts", async () => {
    let current = query("b");
    const asked: FindQuery[] = [];
    const handle = createRef<FindBarHandle>();
    let text = "b b b";
    let revision = 0;
    const provider = createTextFindProvider({ text: () => text });
    const view = await render(() => <FindBar id="find" ref={handle} provider={provider} query={current} revision={revision} autoFocus={false} onQueryChange={next => asked.push(next)} />);
    expect((await view.app.inspect()).focused).toBeNull();
    expect(status(view)).toBe("1 of 3");
    await view.fireEvent.type("find-query", "x");
    // The owner kept its query.
    expect(asked.at(-1)?.text).toBe("bx");
    expect(view.element("find-query")!.value).toBe("b");
    handle.current!.next();
    await view.settle();
    expect(status(view)).toBe("2 of 3");
    text = "b b b b";
    revision++;
    await view.rerender();
    expect(status(view)).toBe("2 of 4");
    current = query("B", { caseSensitive: true });
    await view.rerender();
    expect(status(view)).toBe("No results");
    handle.current!.focus();
    await view.settle();
    expect((await view.app.inspect()).focused).toBe("find-query");
  });

  test("an async provider: only the newest answer counts", async () => {
    const answers: ((status: FindStatus) => void)[] = [];
    const provider: FindProvider = {
      find: () => new Promise(resolve => answers.push(resolve)),
      select() {},
    };
    const view = await render(<FindBar id="find" provider={provider} />);
    await view.fireEvent.type("find-query", "a");
    await view.fireEvent.type("find-query", "b");
    expect(answers).toHaveLength(2);
    answers[1]!({ count: 7, active: 2 });
    await view.settle();
    answers[0]!({ count: 99 });
    await view.settle();
    expect(status(view)).toBe("3 of 7");
  });

  test("a list provider finds across items and highlights each item's own matches", async () => {
    const rows = ["alpha beta", "gamma", "beta beta"];
    const provider = createListFindProvider({ count: () => rows.length, text: item => rows[item]!, setText: (item, text) => { rows[item] = text; } });
    const view = await render(() => (
      <Column>
        <FindBar id="find" provider={provider} defaultQuery={{ text: "beta" }} defaultShowReplace defaultReplacement="B" />
        {rows.map((row, item) => <Text key={item} id={`row-${item}`} highlight={provider.highlightFor(item)}>{row}</Text>)}
      </Column>
    ));
    expect(status(view)).toBe("1 of 3");
    expect(view.element("row-0")!.node.highlight).toMatchObject({ ranges: [{ start: 6, end: 10 }], activeIndex: 0 });
    expect(view.element("row-1")!.node.highlight).toBeUndefined();
    await view.fireEvent.key("Enter", "find-query");
    expect(view.element("row-0")!.node.highlight?.activeIndex).toBeUndefined();
    expect(view.element("row-2")!.node.highlight).toMatchObject({ ranges: [{ start: 0, end: 4 }, { start: 5, end: 9 }], activeIndex: 0 });
    await view.fireEvent.click("find-replace-one");
    expect(rows).toEqual(["alpha beta", "gamma", "B beta"]);
    await view.fireEvent.click("find-replace-all");
    expect(rows).toEqual(["alpha B", "gamma", "B B"]);
  });
});
