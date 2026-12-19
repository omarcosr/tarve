import { afterEach, describe, expect, test } from "bun:test";
import { Button, Column, Input, Pressable, Scroll, Text } from "@tarve/core";
import { cleanup, clipboard, fireEvent, render } from "./index";

afterEach(cleanup);

describe("pointer", () => {
  test("a press that moves less than the drag threshold clicks; past it, a drag drops on the target under it", async () => {
    const log: string[] = [];
    const view = await render(() => (
      <Column gap={20} padding={10}>
        <Pressable id="card" draggable style={{ width: 80, height: 40 }} onClick={() => log.push("click")}
          onDragStart={() => log.push("start")} onDragEnd={({ target, cancelled }) => log.push(`end ${target} ${cancelled}`)} />
        <Column id="bin" style={{ width: 200, height: 80 }} onDrop={({ source }) => log.push(`drop ${source}`)} />
      </Column>
    ));
    const card = (await view.box("card"))!;
    const from = { x: card.x + 40, y: card.y + 20 };
    await fireEvent.drag(from, { x: from.x + 3, y: from.y });
    expect(log).toEqual(["click"]);
    log.length = 0;
    await fireEvent.drag(view.getByTestId("card"), view.getByTestId("bin"));
    expect(log).toEqual(["start", "drop card", "end bin false"]);
  });

  test("pointerDown, pointerMove and pointerUp report the button and where; hover and unhover enter and leave", async () => {
    const log: string[] = [];
    const view = await render(() => (
      <Pressable id="pad" style={{ width: 100, height: 100 }} onHover={(entered) => log.push(entered ? "enter" : "leave")}
        onPointerDown={(event) => log.push(`down ${event.button}`)} onPointerUp={(event) => log.push(`up ${event.button}`)} />
    ));
    await fireEvent.hover(view.getByTestId("pad"));
    await fireEvent.unhover();
    expect(log).toEqual(["enter", "leave"]);
    log.length = 0;
    await fireEvent.pointerDown(view.getByTestId("pad"), { button: 1 });
    await fireEvent.pointerUp(undefined, { button: 1 });
    expect(log).toEqual(["enter", "down 1", "up 1"]);
  });

  test("a touchpad scroll gesture scrolls by its pixels; a pinch reports its cumulative scale", async () => {
    let offset = 0;
    const scales: string[] = [];
    const view = await render(() => (
      <Column>
        <Scroll id="list" style={{ height: 100 }} onScroll={(value) => (offset = value)}>
          {Array.from({ length: 40 }, (_, i) => <Text>Row {String(i)}</Text>)}
        </Scroll>
        <Pressable id="photo" style={{ width: 100, height: 100 }} onPinch={(event) => scales.push(`${event.phase} ${event.scale.toFixed(2)}`)} />
      </Column>
    ));
    await fireEvent.scrollGesture(view.getByTestId("list"), { deltaY: 120 });
    expect(offset).toBe(120);
    await fireEvent.pinch(view.getByTestId("photo"), 2, { steps: 2 });
    expect(scales).toEqual(["start 1.00", "move 1.41", "move 2.00", "end 2.00"]);
  });
});

describe("keyboard", () => {
  test("a chord runs the app's hotkey; a focused field keeps its editing chords; Escape and Space reach the tree", async () => {
    const ran: string[] = [];
    let value = "hello";
    const view = await render(() => (
      <Column>
        <Input id="field" value={value} onChange={(next) => (value = next)} />
        <Button id="go" onClick={() => ran.push("go")}>Go</Button>
      </Column>
    ));
    view.app.registerHotkey("Ctrl+S", () => ran.push("save"));
    view.app.registerHotkey("Ctrl+A", () => ran.push("all"));
    await view.settle();
    await fireEvent.press("Ctrl+S");
    expect(ran).toEqual(["save"]);
    await fireEvent.press("Ctrl+A", view.getByTestId("field"));
    await fireEvent.press("Backspace");
    expect(ran).toEqual(["save"]);
    expect(value).toBe("");
    await fireEvent.press("Shift+H");
    await fireEvent.press("I");
    expect(value).toBe("Hi");
    await fireEvent.press("Space", view.getByTestId("go"));
    expect(ran).toEqual(["save", "go"]);
  });

  test("a physical key: on another layout a shortcut matches the US key at its place too; DOM key events carry key and code", async () => {
    const ran: string[] = [];
    const keys: string[] = [];
    const view = await render(<Text>layout</Text>, { keyboardEvents: true });
    view.app.registerHotkey("Ctrl+K", () => ran.push("palette"));
    view.app.onEvent((event) => {
      if (event.type === "keyboard") keys.push(`${event.phase} ${event.key} ${event.code} ${event.ctrlKey}`);
    });
    await view.settle();
    await fireEvent.press("Ctrl+Л", undefined, { code: "KeyK", text: "л" });
    expect(ran).toEqual(["palette"]);
    expect(keys).toEqual(["down л KeyK true", "up л KeyK true"]);
  });

  test("a Latin layout keeps its own keys: AZERTY's Ctrl+A at KeyQ selects all, never the Ctrl+Q hotkey", async () => {
    const ran: string[] = [];
    let value = "hello";
    const view = await render(() => (
      <Column>
        <Input id="field" value={value} onChange={(next) => (value = next)} />
        <Button id="go">Go</Button>
      </Column>
    ));
    view.app.registerHotkey("Ctrl+Q", () => ran.push("quit"));
    await view.settle();
    await fireEvent.press("Ctrl+A", view.getByTestId("go"), { code: "KeyQ", text: "a" });
    await fireEvent.press("Ctrl+A", view.getByTestId("field"), { code: "KeyQ", text: "a" });
    await fireEvent.press("Backspace");
    expect(value).toBe("");
    expect(ran).toEqual([]);
  });

  test("punctuation on a layout with no Latin letters means the US key where the platform tells the layout: Hebrew's / at KeyQ is Ctrl+Q on Windows and macOS", async () => {
    for (const platform of ["win32", "darwin", "linux"] as const) {
      const ran: string[] = [];
      const view = await render(<Text>layout</Text>, { environment: { platform } });
      view.app.registerHotkey("Ctrl+Q", () => ran.push("Q"));
      view.app.registerHotkey("Ctrl+/", () => ran.push("/"));
      await view.settle();
      await fireEvent.press("Ctrl+/", undefined, { code: "KeyQ", latinLayout: false });
      expect([platform, ...ran]).toEqual([platform, platform === "linux" ? "/" : "Q"]);
      cleanup();
    }
  });

  test("Shift with a letter of another script falls back to the shifted US key at its place: Ctrl+Shift+Ж at Semicolon is Ctrl+Shift+:", async () => {
    const ran: string[] = [];
    const view = await render(<Text>layout</Text>);
    view.app.registerHotkey("Ctrl+Shift+:", () => ran.push(":"));
    view.app.registerHotkey("Ctrl+Shift+;", () => ran.push(";"));
    await view.settle();
    await fireEvent.press("Ctrl+Shift+Ж", undefined, { code: "Semicolon", text: "Ж" });
    expect(ran).toEqual([":"]);
  });

  test("the script is that of what the key types unmodified: Hebrew's Ctrl+Shift+> at Comma, a key typing ת, matches >, then the US <", async () => {
    const ran: string[] = [];
    const view = await render(<Text>layout</Text>, { environment: { platform: "win32" } });
    const own = view.app.registerHotkey("Ctrl+Shift+>", () => ran.push(">"));
    view.app.registerHotkey("Ctrl+Shift+<", () => ran.push("<"));
    await view.settle();
    const hebrew = { code: "Comma", unmodified: "ת", latinLayout: false };
    await fireEvent.press("Ctrl+Shift+>", undefined, hebrew);
    own();
    await fireEvent.press("Ctrl+Shift+>", undefined, hebrew);
    expect(ran).toEqual([">", "<"]);
  });

  test("a character typed through AltGr is its own key, with no US key: € at KeyE", async () => {
    const ran: string[] = [];
    const view = await render(<Text>layout</Text>, { environment: { platform: "win32" } });
    const own = view.app.registerHotkey("€", () => ran.push("€"));
    view.app.registerHotkey("E", () => ran.push("E"));
    await view.settle();
    // On a layout that types no Latin letters: Russian's, whose KeyE types у.
    await fireEvent.press("€", undefined, { code: "KeyE", altGr: true, latinLayout: false });
    own();
    await fireEvent.press("€", undefined, { code: "KeyE", unmodified: "у", altGr: true, latinLayout: false });
    expect(ran).toEqual(["€"]);
  });

  test("Tab and Shift+Tab move focus through the controls in order", async () => {
    const view = await render(
      <Column>
        <Button id="a">A</Button>
        <Input id="b" />
        <Button id="c" disabled>C</Button>
        <Button id="d">D</Button>
      </Column>,
    );
    const order: (string | undefined)[] = [];
    for (let i = 0; i < 4; i++) {
      await fireEvent.tab();
      order.push((await view.focused())?.id);
    }
    await fireEvent.tab({ shift: true });
    order.push((await view.focused())?.id);
    expect(order).toEqual(["a", "b", "d", "a", "d"]);
  });

  test("an IME composition shows its text without onChange until it commits", async () => {
    const changes: string[] = [];
    let value = "";
    const view = await render(() => <Input id="field" value={value} onChange={(next) => { value = next; changes.push(next); }} />);
    await fireEvent.compose(view.getByTestId("field"), ["k", "か"], { commit: false });
    expect(changes).toEqual([]);
    await fireEvent.compose(view.getByTestId("field"), ["かん"], { commit: "漢" });
    expect(changes).toEqual(["漢"]);
    expect(view.getByTestId("field").value).toBe("漢");
  });

  test("a composition focus leaving commits leaves the field composing again when focus comes back", async () => {
    let value = "";
    const view = await render(() => (
      <Column>
        <Input id="a" value={value} onChange={(next) => (value = next)} />
        <Input id="b" />
      </Column>
    ));
    await fireEvent.compose(view.getByTestId("a"), "x", { commit: false });
    view.app.focus("b");
    await view.settle();
    expect(value).toBe("x");
    await fireEvent.compose(view.getByTestId("a"), "y");
    expect(value).toBe("xy");
  });
});

describe("clipboard", () => {
  test("copy, cut and paste go through the clipboard, which app.clipboard reads and the edit menu offers", async () => {
    let first = "hello";
    let second = "";
    const view = await render(() => (
      <Column>
        <Input id="first" value={first} onChange={(next) => (first = next)} />
        <Input id="second" value={second} onChange={(next) => (second = next)} />
      </Column>
    ));
    await fireEvent.press("Ctrl+A", view.getByTestId("first"));
    await fireEvent.press("Ctrl+C");
    expect(clipboard.read().text).toBe("hello");
    expect(await view.app.clipboard.readText()).toBe("hello");
    await fireEvent.paste(view.getByTestId("second"));
    expect(second).toBe("hello");
    await fireEvent.press("Ctrl+A", view.getByTestId("first"));
    await fireEvent.cut();
    expect(first).toBe("");
    await view.app.clipboard.writeText("from the app");
    await fireEvent.contextMenu(view.getByTestId("first"));
    expect((await view.editMenu())?.items.find((item) => item.action === "paste")?.enabled).toBe(true);
    await fireEvent.chooseMenuItem("paste");
    expect(first).toBe("from the app");
    await fireEvent.paste(view.getByTestId("second"), " and more");
    expect(second).toBe("hello and more");
  });

  test("cleanup empties the clipboard", async () => {
    clipboard.write({ text: "left over" });
    cleanup();
    expect(clipboard.read()).toEqual({});
  });
});
