import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { Button, Checkbox, Column, Field, Input, Pressable, Scroll, Slider, Switch, Text, View, VirtualList, Window, darkTheme, signal, type AccessibleActionEvent } from "@tarve/core";
import { Counter } from "../smoke/scenarios";
import { cleanup, fireEvent, installClock, render, tarveMatchers, toMatchImageSnapshot, waitFor, waitForElementToBeRemoved, within } from "./index";

const snapshots = resolve(import.meta.dirname, "../__snapshots__");

afterEach(cleanup);

describe("@tarve/test", () => {
  test("counter: click through native hit testing updates the text", async () => {
    const state = { count: 0 };
    const view = await render(<Counter state={state} />, { width: 320, height: 160 });
    expect(view.getByText("Count: 0").id).toBe("count");
    await fireEvent.click(view.getByRole("button", { name: "Increment" }));
    await view.fireEvent.click(view.getByText("Increment"));
    expect(state.count).toBe(2);
    expect(view.getByTestId("count").text).toBe("Count: 2");
    expect(view.queryByText("Count: 0")).toBeNull();
    await view.fireEvent.click("dec", { via: "event" });
    expect(view.getByTestId("count").text).toBe("Count: 1");
  });

  test("elements are live and identity-stable across re-renders", async () => {
    const state = { count: 0 };
    const view = await render(<Counter state={state} />);
    const count = view.getByTestId("count");
    await fireEvent.click(view.getByRole("button", { name: /inc/i }));
    expect(count.text).toBe("Count: 1");
    expect(view.getByText(/Count/)).toBe(count);
    expect(count.parent?.kind).toBe("column");
  });

  test("typing into an input: label queries, onChange and {Enter} submit", async () => {
    let name = "";
    let submitted = "";
    const view = await render(() => (
      <Column gap={8} padding={16}>
        <Field label="Your name">
          <Input id="name" value={name} placeholder="Ada Lovelace" onChange={(next) => (name = next)} onSubmit={(value) => (submitted = value)} />
        </Field>
        <Text>Hello {name || "stranger"}</Text>
      </Column>
    ));
    const field = view.getByLabel("Your name");
    expect(field.id).toBe("name");
    expect(view.getByPlaceholder("Ada Lovelace")).toBe(field);
    expect(view.getByRole("textbox", { name: "Your name" })).toBe(field);
    await fireEvent.type(field, "Grace");
    expect(name).toBe("Grace");
    expect(field.value).toBe("Grace");
    expect(view.getByDisplayValue("Grace")).toBe(field);
    expect(view.getByText("Hello Grace")).toBeDefined();
    await fireEvent.type(field, " Hopper{Enter}");
    expect(submitted).toBe("Grace Hopper");
    await fireEvent.type(field, "Ada", { clear: true });
    expect(name).toBe("Ada");
    await fireEvent.clear(field);
    expect(name).toBe("");
    await view.findByText("Hello stranger");
  });

  test("a label inside a paragraph is a run of its text and names its control by its live text", async () => {
    const count = signal(1);
    const view = await render(() => (
      <Column>
        <p id="intro">Your <label id="name-label" htmlFor="name">name {count}</label>:</p>
        <input id="name" />
      </Column>
    ));
    const read = async () => {
      const label = (await view.app.inspect()).nodes.find((node) => node.id === "name-label");
      return { text: view.getByTestId("intro").text, field: view.getByRole("textbox", { name: `name ${count.value}` }).id, label: label?.control?.label, height: label?.height };
    };
    expect(await read()).toEqual({ text: "Your name 1:", field: "name", label: "name 1", height: 0 });
    count.value = 22;
    await view.settle();
    expect(await read()).toEqual({ text: "Your name 22:", field: "name", label: "name 22", height: 0 });
  });

  test("a label for a radio input names the radio and its click checks it", async () => {
    const view = await render(() => (
      <Column>
        <input id="red" type="radio" name="colour" value="red" />
        <label id="red-label" htmlFor="red">Red</label>
      </Column>
    ));
    const radio = view.getByRole("radio", { name: "Red" });
    expect(radio.checked).toBe(false);
    await fireEvent.click(view.getByTestId("red-label"));
    expect(view.getByRole("radio", { name: "Red" }).checked).toBe(true);
  });

  test("role queries: implicit and declared roles, names and states", async () => {
    let agree = false;
    let dark = true;
    const view = await render(() => (
      <Column gap={8} padding={16}>
        <Button>Save</Button>
        <Button variant="outline" disabled>Cancel</Button>
        <Checkbox label="I agree" checked={agree} onCheckedChange={(next) => (agree = next)} />
        <Switch label="Dark mode" checked={dark} onCheckedChange={(next) => (dark = next)} />
        <Input placeholder="Search" type="search" />
      </Column>
    ));
    expect(view.getAllByRole("button").map((button) => button.name)).toEqual(["Save", "Cancel"]);
    expect(view.getByRole("button", { name: "Cancel" }).disabled).toBe(true);
    expect(view.getByRole("button", { disabled: false }).name).toBe("Save");
    expect(view.getByRole("searchbox").placeholder).toBe("Search");
    expect(view.queryByRole("slider")).toBeNull();
    expect(() => view.getByRole("button")).toThrow(/Found 2 elements by role "button"/);
    expect(() => view.getByRole("link")).toThrow(/Unable to find an element by role "link"/);

    const checkbox = view.getByRole("checkbox", { name: "I agree" });
    expect(checkbox.checked).toBe(false);
    expect(view.getByLabel("I agree")).toBe(checkbox);
    await fireEvent.click(checkbox);
    expect(agree).toBe(true);
    expect(view.getByRole("checkbox", { checked: true })).toBe(checkbox);

    await fireEvent.click(view.getByRole("switch", { name: "Dark mode" }));
    expect(dark).toBe(false);
    expect(view.getByRole("switch").checked).toBe(false);
  });

  test("disabled buttons ignore pointer clicks like a user would see", async () => {
    let clicks = 0;
    const view = await render(<Button disabled onClick={() => clicks++}>Locked</Button>);
    await fireEvent.click(view.getByRole("button", { name: "Locked" }));
    expect(clicks).toBe(0);
  });

  test("a disabled container or fieldset takes no clicks or Tab until enabled; inert lets presses through", async () => {
    let disabled = true;
    const clicks: string[] = [];
    const view = await render(() => (
      <Column gap={8} padding={8}>
        <Input id="first" />
        <Column id="form" disabled={disabled}>
          <Button id="save" onClick={() => clicks.push("save")}>Save</Button>
        </Column>
        <fieldset disabled={disabled}>
          <legend id="legend">Account</legend>
          <input id="email" />
        </fieldset>
        <Pressable id="behind" onClick={() => clicks.push("behind")} style={{ padding: 8 }}>
          <View id="cover" inert><Button id="more" onClick={() => clicks.push("more")}>More</Button></View>
        </Pressable>
      </Column>
    ));
    const tabFrom = async (id: string) => {
      await fireEvent.key("Tab", id);
      return (await view.app.inspect()).focused;
    };
    expect(view.getByRole("button", { name: "Save" }).disabled).toBe(true);
    expect(view.getByTestId("email").disabled).toBe(true);
    expect(view.getByTestId("legend").disabled).toBe(false);
    expect(view.queryByRole("button", { name: "More" })).toBeNull();
    expect(view.getByRole("button", { name: "More", hidden: true }).inert).toBe(true);
    await fireEvent.click("save");
    await fireEvent.click("more");
    expect(clicks).toEqual(["behind"]);
    expect(await tabFrom("first")).toBe("behind");

    disabled = false;
    view.app.update();
    await view.settle();
    expect(view.getByRole("button", { name: "Save" }).disabled).toBe(false);
    await fireEvent.click("save");
    expect(clicks).toEqual(["behind", "save"]);
    expect(await tabFrom("first")).toBe("save");
    expect(await tabFrom("save")).toBe("email");
    expect(await tabFrom("email")).toBe("behind");
  });

  test("Tab selects a field's text, a container hears focus enter and leave, and focus may skip scrolling", async () => {
    let name = "Ada";
    const moves: string[] = [];
    const view = await render(() => (
      <Column gap={8} padding={8}>
        <Input id="first" />
        <Column id="group" onFocusEnter={(event) => moves.push(`enter ${event.target} from ${event.relatedTarget}`)}
          onFocusLeave={(event) => moves.push(`leave ${event.target} to ${event.relatedTarget}`)}>
          <Input id="name" value={name} onChange={(next) => (name = next)} />
          <Input id="other" />
        </Column>
        <Scroll id="list" style={{ height: 80 }}>
          {Array.from({ length: 20 }, (_, i) => <Text>Row {String(i)}</Text>)}
          <Input id="far" />
        </Scroll>
      </Column>
    ));
    await fireEvent.key("Tab", "first");
    view.app.debug({ type: "input", action: "text", text: "Grace" });
    await view.settle();
    expect(name).toBe("Grace");
    await fireEvent.key("Tab");
    await fireEvent.key("Tab");
    expect(moves).toEqual(["enter name from first", "leave other to far"]);

    const scrolled = async () => (await view.app.inspect()).nodes.find((node) => node.id === "list")!.scroll;
    expect(await scrolled()).toBeGreaterThan(0);
    view.app.blur();
    await fireEvent.scroll("list", -10_000);
    expect(await scrolled()).toBe(0);
    view.app.focus("far", { preventScroll: true });
    await view.settle();
    expect((await view.app.inspect()).focused).toBe("far");
    expect(await scrolled()).toBe(0);
    view.app.blur();
    view.app.focus("far");
    await view.settle();
    expect(await scrolled()).toBeGreaterThan(0);
  });

  test("within, getAll and the printed tree", async () => {
    const view = await render(
      <Column>
        <View id="left"><Text>One</Text><Text>Two</Text></View>
        <View id="right"><Text>One</Text></View>
      </Column>,
    );
    expect(view.getAllByText("One")).toHaveLength(2);
    expect(within(view.getByTestId("right")).getAllByText(/./)).toHaveLength(1);
    expect(within(view.getByTestId("left")).queryByText("Two")).not.toBeNull();
    expect(view.getAllByText("one", { exact: false })).toHaveLength(2);
    expect(view.debug()).toContain('<view#left>');
    expect(() => view.getByText("Three")).toThrow(/text "Three"[\s\S]*<view#right>/);
  });

  test("findBy and waitFor wait for asynchronous updates on the fake clock; rerender swaps the view", async () => {
    const clock = installClock();
    let loaded = false;
    const view = await render(() => <Text>{loaded ? "Loaded" : "Loading…"}</Text>);
    setTimeout(() => {
      loaded = true;
      view.app.update();
    }, 5000);
    expect((await view.findByText("Loaded", undefined, { timeout: 6000, interval: 500 })).kind).toBe("text");
    expect(clock.elapsed).toBe(5000);
    await waitForElementToBeRemoved(() => view.queryByText("Loading…"));

    await view.rerender(<Text>Second view</Text>);
    expect(view.getByText("Second view")).toBeDefined();
    await waitFor(() => expect(view.queryByText("Loaded")).toBeNull());
    await expect(view.findByText("Never", undefined, { timeout: 100 })).rejects.toThrow(/waitFor timed out after 100ms/);
  });

  test("without a fake clock, waitFor retries on real time: it resolves once a real timer fired and times out at its deadline", async () => {
    let fired = false;
    setTimeout(() => (fired = true), 20);
    await waitFor(() => expect(fired).toBe(true), { interval: 5 });
    const start = performance.now();
    await expect(waitFor(() => { throw new Error("never"); }, { timeout: 50, interval: 10 })).rejects.toThrow("waitFor timed out after 50ms: never");
    expect(performance.now() - start).toBeGreaterThanOrEqual(50);
  });

  test("a layout node slides to its new box on the motion clock, and a click finds it where it is painted", async () => {
    const clicks: string[] = [];
    let items = ["b"];
    const view = await render(() => (
      <Column gap={10}>
        {items.map(id => (
          <Pressable key={id} id={id} layout onClick={() => clicks.push(id)}
            style={{ width: 100, height: 40, transition: { layout: { duration: 100, easing: "linear" } } }} />
        ))}
      </Column>
    ), { width: 320, height: 240 });
    const before = (await view.box("b"))!;
    items = ["a", "b"];
    view.app.update();
    await view.settle();
    expect((await view.box("b"))!.y).toBe(before.y + 50);
    expect((await view.box("b"))!.animatedBox).toEqual({ x: before.x, y: before.y, width: 100, height: 40 });
    await view.advance(50);
    expect((await view.box("b"))!.animatedBox!.y).toBe(before.y + 25);
    // Its layout box's centre (y + 70) is past where it paints (y + 25 to y + 65): a user clicks what they see.
    await fireEvent.click("b");
    view.app.debug({ type: "input", action: "move", x: before.x + 50, y: before.y + 80 });
    view.app.debug({ type: "input", action: "down" });
    view.app.debug({ type: "input", action: "up" });
    await view.settle();
    expect(clicks).toEqual(["b"]);
    await view.advance(50);
    const settled = (await view.box("b"))!;
    expect(settled.animatedBox).toBeUndefined();
    expect(settled.y).toBe(before.y + 50);
  });

  test("keys and scrolling go through the native tree", async () => {
    let pressed = 0;
    let volume = 50;
    let offset = 0;
    const view = await render(() => (
      <Column gap={8} padding={8}>
        <Input id="field" />
        <Button id="go" onClick={() => pressed++}>Go</Button>
        <Slider label="Volume" value={volume} onValueChange={(next) => (volume = next)} />
        <Scroll id="list" style={{ height: 100 }} onScroll={(value) => (offset = value)}>
          {Array.from({ length: 30 }, (_, i) => <Text>Row {String(i)}</Text>)}
        </Scroll>
      </Column>
    ));
    await fireEvent.key("Enter", "go");
    expect(pressed).toBe(1);
    await fireEvent.key("Tab", "field");
    expect((await view.app.inspect()).focused).toBe("go");
    const slider = view.getByRole("slider", { name: "Volume" });
    await fireEvent.key("ArrowRight", slider);
    expect(volume).toBe(51);
    expect(slider.node.control?.value).toBe(51);
    await fireEvent.scroll(view.getByTestId("list"), 120);
    expect(offset).toBeGreaterThan(0);
  });

  test("a drag from another app reaches the data drop target, drops its data and scrolls a list at its edge on the clock", async () => {
    const log: unknown[] = [];
    let offset = 0;
    let effect: "copy" | "none" = "copy";
    const view = await render(() => (
      <Column>
        <View id="zone" dropEffect={effect} style={{ width: 200, height: 60 }}
          onDataDragEnter={event => { log.push(["enter", event.types]); if (!event.types.includes("text")) effect = "none"; }}
          onDataDragLeave={() => log.push(["leave"])}
          onDataDrop={event => log.push(["drop", event.text, event.urls, event.effect])} />
        <Scroll id="list" style={{ height: 100 }} onScroll={(value) => (offset = value)}>
          {Array.from({ length: 30 }, (_, i) => <Text>Row {String(i)}</Text>)}
        </Scroll>
      </Column>
    ));
    await fireEvent.dragOver("zone", { text: "hello", urls: ["https://a.test/"] });
    await fireEvent.drop("zone", { text: "hello", urls: ["https://a.test/"] });
    expect(log).toEqual([["enter", ["text", "urls"]], ["drop", "hello", ["https://a.test/"], "copy"]]);

    log.length = 0;
    await fireEvent.dragOver("zone", { paths: ["C:/a.png"] });
    await fireEvent.drop("zone", { paths: ["C:/a.png"] });
    expect(log).toEqual([["enter", ["files"]], ["leave"]]);

    const list = (await view.box("list"))!;
    await fireEvent.dragOver("list", { text: "x" }, { offset: { x: 20, y: list.height - 4 } });
    expect(offset).toBe(0);
    await view.advance(200);
    expect(offset).toBeGreaterThan(0);
    await fireEvent.dragLeave("list");
    const stopped = offset;
    await view.advance(200);
    expect(offset).toBe(stopped);
  });

  test("keys scroll a focused Scroll and VirtualList; a focused button keeps Enter and Space", async () => {
    let pressed = 0;
    let offset = 0;
    let max = 0;
    let listOffset = 0;
    const items = Array.from({ length: 200 }, (_, i) => `Item ${i}`);
    const view = await render(() => (
      <Column>
        <Scroll id="page" focusable style={{ height: 100 }} onScroll={(value, end) => ((offset = value), (max = end))}>
          <Button id="go" onClick={() => pressed++}>Go</Button>
          {Array.from({ length: 30 }, (_, i) => <Text>Row {String(i)}</Text>)}
        </Scroll>
        <VirtualList
          id="list"
          focusable
          items={items}
          itemHeight={20}
          height={100}
          offset={listOffset}
          renderItem={(item) => <Text>{item}</Text>}
          onScroll={(value) => (listOffset = value)}
        />
      </Column>
    ));
    const settle = () => view.advance(500);

    await fireEvent.key("PageDown", "page");
    await settle();
    expect(offset).toBeGreaterThan(50);
    expect(offset).toBeLessThan(100);
    await fireEvent.key("End");
    await settle();
    expect(max).toBeGreaterThan(0);
    expect(offset).toBe(max);
    await fireEvent.key("Home");
    await settle();
    expect(offset).toBe(0);

    await fireEvent.key("Space", "go");
    await fireEvent.key("Enter");
    await settle();
    expect(pressed).toBe(2);
    expect(offset).toBe(0);

    expect(view.queryByText("Item 199")).toBeNull();
    await fireEvent.key("End", "list");
    await settle();
    expect(listOffset).toBe(200 * 20 - 100);
    expect(view.getByText("Item 199")).toBeDefined();
    await fireEvent.key("ArrowUp");
    await settle();
    expect(listOffset).toBeLessThan(200 * 20 - 100);
  });

  test("keys go on scrolling a VirtualList once its focused row has scrolled out of the window", async () => {
    let offset = 0;
    const items = Array.from({ length: 200 }, (_, i) => `Item ${i}`);
    const view = await render(() => (
      <VirtualList
        id="list"
        items={items}
        itemHeight={30}
        height={150}
        offset={offset}
        renderItem={(item, i) => <Button id={`b${i}`}>{item}</Button>}
        onScroll={(value) => (offset = value)}
      />
    ));
    await fireEvent.key("PageDown", "b0");
    for (let page = 1; page < 5; page++) {
      await view.advance(500);
      await fireEvent.key("PageDown");
    }
    await view.advance(500);
    expect(view.queryByText("Item 0")).toBeNull();
    // Five pages of the 150 px viewport, each less its 18.75 px overlap.
    expect(offset).toBeCloseTo(5 * (150 - 150 / 8));
  });

  test("End takes a variable VirtualList to its last row when its rows come out taller than the estimate", async () => {
    let offset = 0;
    let max = 0;
    const items = Array.from({ length: 500 }, (_, i) => `Item ${i}`);
    const view = await render(() => (
      <VirtualList
        id="list"
        focusable
        items={items}
        estimatedItemHeight={30}
        height={300}
        offset={offset}
        keyForItem={(item) => item}
        renderItem={(item) => <Text style={{ height: 60, shrink: 0 }}>{item}</Text>}
        onScroll={(value, end) => ((offset = value), (max = end))}
      />
    ));
    await fireEvent.key("End", "list");
    for (let frame = 0; frame < 80; frame++) await view.advance(16);
    expect(max).toBeGreaterThan(500 * 30 - 300);
    expect(offset).toBe(max);
    const list = (await view.box("list"))!;
    const last = (await view.box(view.getByText("Item 499")))!;
    expect(last.y + last.height).toBeCloseTo(list.y + list.height);
  });

  test("a visibility: hidden button keeps its space but takes no click; a visible child of a hidden box does", async () => {
    let ghost = 0;
    let shown = 0;
    let under = 0;
    const view = await render(() => (
      <Column>
        <Pressable id="under" onClick={() => under++} style={{ width: 120, height: 40 }}>
          <Button id="ghost" onClick={() => ghost++} style={{ visibility: "hidden", width: 120, height: 40 }}>Ghost</Button>
        </Pressable>
        <View id="panel" style={{ visibility: "hidden" }}>
          <Button id="shown" onClick={() => shown++} style={{ visibility: "visible" }}>Shown</Button>
        </View>
      </Column>
    ));
    const box = (await view.box("ghost"))!;
    expect(box.height).toBe(40);
    expect((await view.box("panel"))!.y).toBeGreaterThanOrEqual(box.y + box.height);
    await fireEvent.click("ghost");
    expect([ghost, under]).toEqual([0, 1]);
    await fireEvent.click("shown");
    expect(shown).toBe(1);
  });

  test("pointer handlers get the press's button, place and click count, and a double click", async () => {
    const log: unknown[] = [];
    const view = await render(() => (
      <Column padding={20}>
        <Pressable
          id="pad"
          style={{ width: 100, height: 40 }}
          onPointerDown={(event) => log.push(["down", event.button, event.clickCount, event.pointerType, event.pressure])}
          onPointerUp={(event) => log.push(["up", event.button, event.clickCount])}
          onClick={(event) => log.push(["click", event?.clickCount, event?.detail])}
          onDoubleClick={(event) => log.push(["double", event.clickCount, event.x, event.y, event.windowX, event.windowY])}
        />
      </Column>
    ));
    const box = (await view.box("pad"))!;
    await fireEvent.doubleClick("pad");
    expect(log).toEqual([
      ["down", 0, 1, "mouse", 0.5], ["up", 0, 1], ["click", 1, 1],
      ["down", 0, 2, "mouse", 0.5], ["up", 0, 2], ["click", 2, 2],
      ["double", 2, box.width / 2, box.height / 2, box.x + box.width / 2, box.y + box.height / 2],
    ]);

    log.length = 0;
    await view.advance(1000);
    await fireEvent.click("pad");
    expect(log.at(-1)).toEqual(["click", 1, 1]);

    log.length = 0;
    view.app.debug({ type: "input", action: "down", button: 2 });
    view.app.debug({ type: "input", action: "up", button: 2 });
    await view.settle();
    expect(log).toEqual([["down", 2, 1, "mouse", 0.5], ["up", 2, 1]]);
  });

  test("separate clicks are single clicks and a double click counts 1 then 2 whatever came before", async () => {
    const log: unknown[] = [];
    let value = "hello world";
    const view = await render(() => (
      <Column padding={20}>
        <Pressable
          id="pad"
          style={{ width: 100, height: 40 }}
          onClick={(event) => log.push(["click", event?.clickCount])}
          onDoubleClick={(event) => log.push(["double", event.clickCount])}
        />
        <Input id="field" style={{ width: 300 }} value={value} onChange={(next) => (value = next)} />
      </Column>
    ));
    for (let i = 0; i < 3; i++) await fireEvent.click("pad");
    expect(log).toEqual([["click", 1], ["click", 1], ["click", 1]]);

    log.length = 0;
    await fireEvent.doubleClick("pad");
    expect(log).toEqual([["click", 1], ["click", 2], ["double", 2]]);

    await fireEvent.click("field");
    await fireEvent.click("field");
    view.app.debug({ type: "input", action: "text", text: "Z" });
    await view.settle();
    expect(value.replace("Z", "")).toBe("hello world");
  });

  test("onWheel sees each turn, and preventDefault keeps the scroll area under it still", async () => {
    let offset = 0;
    let prevent = true;
    const wheels: unknown[] = [];
    await render(() => (
      <Scroll id="list" style={{ height: 100 }} onScroll={(value) => (offset = value)}>
        <View
          id="canvas"
          style={{ height: 400, shrink: 0 }}
          onWheel={(event) => {
            wheels.push([event.deltaX, event.deltaY, event.pointerType]);
            if (prevent) event.preventDefault();
          }}
        />
      </Scroll>
    ));
    await fireEvent.scroll("list", 120);
    expect(wheels).toEqual([[0, 120, "mouse"]]);
    expect(offset).toBe(0);
    prevent = false;
    await fireEvent.scroll("list", 120);
    expect(wheels).toHaveLength(2);
    expect(offset).toBeGreaterThan(0);
  });

  test("touch: a long press selects a word with handles and a toolbar; typing or a mouse ends them", async () => {
    let value = "hello world";
    const view = await render(() => (
      <Column padding={20} gap={8}>
        <Input id="field" style={{ width: 300 }} value={value} onChange={(next) => (value = next)} />
        <Text id="words" style={{ userSelect: "text" }}>Selectable words</Text>
      </Column>
    ));
    const field = (await view.box("field"))!;
    const hello = { x: field.x + 14, y: field.y + field.height / 2 };
    const middle = (item: { x: number; y: number; width: number; height: number }) => ({ x: item.x + item.width / 2, y: item.y + item.height / 2 });

    await fireEvent.longPress(hello);
    let touch = await view.touchSelection();
    expect(touch?.target).toBe("field");
    expect(touch?.handles.map((handle) => handle.handle)).toEqual(["start", "end"]);
    // The browser build has no clipboard text: no Paste.
    expect(touch?.toolbar?.items.map((item) => item.action)).toEqual(["cut", "copy", "selectAll"]);

    // Select All on the toolbar: everything, its handles, and the toolbar without Select All.
    await fireEvent.tap(middle(touch!.toolbar!.items.find((item) => item.action === "selectAll")!));
    touch = await view.touchSelection();
    expect(touch?.handles.map((handle) => handle.handle)).toEqual(["start", "end"]);
    expect(touch?.toolbar?.items.map((item) => item.action)).toEqual(["cut", "copy"]);
    await fireEvent.type("field", "!");
    expect(value).toBe("!");
    expect(await view.touchSelection()).toBeNull();

    // A tap leaves the caret with one handle; dragging it moves the caret.
    await fireEvent.tap(hello);
    touch = await view.touchSelection();
    expect(touch?.handles.map((handle) => handle.handle)).toEqual(["caret"]);
    expect(touch?.toolbar).toBeNull();
    await fireEvent.type("field", "hello world", { clear: true });
    await fireEvent.tap(hello);
    const caret = middle((await view.touchSelection())!.handles[0]!);
    await fireEvent.touchDrag(caret, { x: field.x + field.width - 4, y: caret.y });
    await fireEvent.type("field", "?");
    expect(value).toBe("hello world?");

    // Selectable text: Copy and Select All; a mouse ends it.
    const words = (await view.box("words"))!;
    await fireEvent.longPress({ x: words.x + 4, y: words.y + words.height / 2 });
    touch = await view.touchSelection();
    expect(touch?.target).toBe("words");
    expect(touch?.toolbar?.items.map((item) => item.action)).toEqual(["copy", "selectAll"]);
    await fireEvent.hover("field");
    expect(await view.touchSelection()).toBeNull();
  });

  test("a text field's edit menu opens from a secondary click or the Menu key and its items edit as their shortcuts do", async () => {
    let value = "hello world";
    const asked: string[] = [];
    const view = await render(() => (
      <Column padding={20} gap={8}>
        <Input id="field" style={{ width: 300 }} value={value} onChange={(next) => (value = next)} />
        <Input id="own" style={{ width: 300 }} value="own" onContextMenu={(event) => { asked.push("own"); event.preventDefault(); }} />
        <Input id="seen" style={{ width: 300 }} value="seen" onContextMenu={() => asked.push("seen")} />
      </Column>
    ));
    const state = async () => (await view.editMenu())?.items.map((item) => `${item.action}${item.enabled ? "" : " (off)"}`);

    await fireEvent.contextMenu("field");
    expect((await view.editMenu())?.target).toBe("field");
    expect(await state()).toEqual(["undo (off)", "redo (off)", "cut (off)", "copy (off)", "paste (off)", "delete (off)", "selectAll"]);
    await fireEvent.chooseMenuItem("selectAll");
    expect(await view.editMenu()).toBeNull();

    await fireEvent.contextMenu("field", { via: "keyboard" });
    expect(await state()).toEqual(["undo (off)", "redo (off)", "cut", "copy", "paste (off)", "delete", "selectAll"]);
    await fireEvent.chooseMenuItem("delete");
    expect(value).toBe("");
    await fireEvent.contextMenu("field", { via: "keyboard" });
    await expect(fireEvent.chooseMenuItem("copy")).rejects.toThrow(/disabled/);
    await fireEvent.chooseMenuItem("undo");
    expect(value).toBe("hello world");

    // onContextMenu runs first; preventDefault keeps the built-in menu shut.
    await fireEvent.contextMenu("own");
    expect(await view.editMenu()).toBeNull();
    await fireEvent.contextMenu("seen");
    expect((await view.editMenu())?.target).toBe("seen");
    expect(asked).toEqual(["own", "seen"]);
    await fireEvent.key("Escape");
    expect(await view.editMenu()).toBeNull();
  });

  test("a double click in an input selects the word under the pointer", async () => {
    let value = `x ${"m".repeat(60)} y`;
    const view = await render(() => (
      <Column padding={8}>
        <Input id="field" style={{ width: 200 }} value={value} onChange={(next) => (value = next)} />
      </Column>
    ));
    await fireEvent.doubleClick("field");
    view.app.debug({ type: "input", action: "text", text: "Z" });
    await view.settle();
    expect(value).toBe("x Z y");
  });

  test("ARIA roles, names and states: queries read them as a screen reader does", async () => {
    let expanded = false;
    const view = await render(() => (
      <Column>
        <View role="navigation" aria-label="Main"><Button id="menu" aria-expanded={expanded} onClick={() => (expanded = !expanded)}>Menu</Button></View>
        <Text id="dialog-title">Settings</Text>
        <View id="dialog" role="dialog" aria-labelledby="dialog-title" aria-label="Ignored" />
        <Button id="bold" aria-pressed="mixed">B</Button>
        <Checkbox id="all" label="All" checked={false} aria-checked="mixed" />
        <View role="group" aria-disabled><Button id="off">Off</Button></View>
        <View role="none"><Button id="kept">Kept</Button></View>
      </Column>
    ));
    expect(view.getByRole("navigation", { name: "Main" })).toBeDefined();
    expect(view.getByRole("dialog", { name: "Settings" }).id).toBe("dialog");
    expect(view.getByRole("button", { pressed: "mixed" }).id).toBe("bold");
    expect(view.getByRole("checkbox", { name: "All", checked: "mixed" }).id).toBe("all");
    expect(view.getByRole("button", { name: "Off" }).disabled).toBe(true);
    expect(view.getByRole("button", { name: "Kept" }).id).toBe("kept");
    await fireEvent.click(view.getByRole("button", { name: "Menu", expanded: false }));
    expect(view.getByRole("button", { name: "Menu" }).expanded).toBe(true);
  });

  test("a canvas's virtual accessible nodes take the actions a screen reader asks of them", async () => {
    const actions: string[] = [];
    const view = await render(
      <Column>
        <canvas id="chart" width={100} height={100} role="figure" aria-label="Sales" onAccessibleAction={(event) => actions.push(`${event.node} ${event.action} ${event.value ?? ""}`.trim())}
          aria={{ nodes: [
            { id: "bar-1", role: "button", label: "January", x: 0, y: 0, width: 20, height: 80, actions: ["click"] },
            { id: "bars", role: "group", label: "More", x: 0, y: 0, width: 100, height: 80, children: [
              { id: "zoom", role: "slider", label: "Zoom", valueNow: 2, x: 0, y: 80, width: 100, height: 10, actions: ["setValue", "increment"] },
            ] },
            { id: "bar-2", role: "button", label: "February", disabled: true, x: 30, y: 0, width: 20, height: 80, actions: ["click"] },
          ] }} />
      </Column>,
    );
    const chart = view.getByRole("figure", { name: "Sales" });
    expect(chart.accessibleNodes.map((node) => node.label)).toEqual(["January", "More", "February"]);
    await fireEvent.accessibleAction(chart, "bar-1", "click");
    await fireEvent.accessibleAction(chart, "zoom", "setValue", 5);
    expect(actions).toEqual(["bar-1 click", "zoom setValue 5"]);
    await expect(fireEvent.accessibleAction(chart, "bar-1", "increment")).rejects.toThrow(/does not take increment/);
    await expect(fireEvent.accessibleAction(chart, "bar-2", "click")).rejects.toThrow(/disabled/);
    expect(actions).toEqual(["bar-1 click", "zoom setValue 5"]);
  });

  test("a role native does not know is passed over for the next, and what screen readers skip is left out of role queries", async () => {
    const view = await render(
      <Column>
        <View id="nav" role={"landmark navigation" as never} aria-label="Main" />
        <Button id="save" role={"widget" as never}>Save</Button>
        <View id="logo" role="image" aria-label="Logo" />
        <View aria-hidden><Button id="secret">Secret</Button></View>
        <View inert><Button id="frozen">Frozen</Button></View>
      </Column>,
    );
    expect(view.getByRole("navigation", { name: "Main" }).id).toBe("nav");
    expect(view.getByRole("button", { name: "Save" }).id).toBe("save");
    expect(view.getByRole("img", { name: "Logo" }).id).toBe("logo");
    expect(view.queryByRole("button", { name: "Secret" })).toBeNull();
    expect(view.queryByRole("button", { name: "Frozen" })).toBeNull();
    expect(view.getAllByRole("button", { hidden: true }).map((element) => element.id)).toEqual(["save", "secret", "frozen"]);
  });

  test("role queries leave out what display: none hides, and the window keeps its own role, as native reads them", async () => {
    const view = await render(
      <Window id="app" role="main" width={320} height={160}>
        <View style={{ display: "none" }}><Button id="gone">Gone</Button></View>
        <Button id="shown">Shown</Button>
      </Window>,
    );
    expect(view.queryAllByRole("button").map((element) => element.id)).toEqual(["shown"]);
    expect(view.getAllByRole("button", { hidden: true }).map((element) => element.id)).toEqual(["gone", "shown"]);
    expect(view.getByRole("window").id).toBe("app");
    expect(view.queryByRole("main")).toBeNull();
  });

  test("an aria-disabled virtual node, or one an aria-disabled node holds, takes focus and no other action", async () => {
    const actions: string[] = [];
    const heard = (event: AccessibleActionEvent) => actions.push(`${event.node} ${event.action}`);
    const bar = (id: string) => ({ id, role: "button" as const, label: id, x: 0, y: 0, width: 10, height: 10, actions: ["focus" as const, "click" as const] });
    const view = await render(
      <Column>
        <canvas id="chart" width={100} height={100} onAccessibleAction={heard}
          aria={{ nodes: [{ id: "off", role: "group", disabled: true, x: 0, y: 0, width: 50, height: 50, children: [bar("inner")] }, bar("on")] }} />
        <View aria-disabled>
          <canvas id="plot" width={100} height={100} onAccessibleAction={heard} aria={{ nodes: [bar("held")] }} />
        </View>
      </Column>,
    );
    for (const [host, node] of [["chart", "inner"], ["plot", "held"]] as const) {
      await expect(fireEvent.accessibleAction(view.getByTestId(host), node, "click")).rejects.toThrow(/disabled/);
      await fireEvent.accessibleAction(view.getByTestId(host), node, "focus");
    }
    await fireEvent.accessibleAction(view.getByTestId("chart"), "on", "click");
    expect(actions).toEqual(["inner focus", "held focus", "on click"]);
  });

  test("app.announce: what screen readers were asked to say", async () => {
    const view = await render(<Text>Inbox</Text>);
    view.app.announce("3 new messages");
    view.app.announce("Connection lost", { politeness: "assertive" });
    await view.settle();
    expect(view.announcements()).toEqual([
      { text: "3 new messages", politeness: "polite" },
      { text: "Connection lost", politeness: "assertive" },
    ]);
  });

  test("unmount closes the app", async () => {
    const view = await render(<Text>Bye</Text>);
    view.unmount();
    await view.app.closed;
    expect(() => view.snapshot()).toThrow(/closed/);
  });

  test("snapshot returns PNG bytes and matches the stored image", async () => {
    const state = { count: 3 };
    const view = await render(
      () => (
        <Window width={320} height={160} theme={darkTheme}>
          <Counter state={state} />
        </Window>
      ),
    );
    const png = view.snapshot();
    expect([...png.slice(0, 8)]).toEqual([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    await toMatchImageSnapshot(view, join(snapshots, "counter.png"));

    // A changed frame fails at zero tolerance and passes with a loose enough diff threshold.
    await fireEvent.click(view.getByRole("button", { name: "Increment" }));
    const dir = mkdtempSync(join(tmpdir(), "tarve-test-"));
    try {
      const file = join(dir, "counter.png");
      await toMatchImageSnapshot(view, file, { update: true });
      await fireEvent.click(view.getByRole("button", { name: "Increment" }));
      await expect(toMatchImageSnapshot(view, file)).rejects.toThrow(/differs/);
      expect(existsSync(join(dir, "counter.actual.png"))).toBe(true);
      const comparison = await toMatchImageSnapshot(view, file, { maxDifferenceRatio: 0.05 });
      expect(comparison?.differentPixels).toBeGreaterThan(0);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("expect.extend(tarveMatchers)", async () => {
    expect.extend(tarveMatchers);
    const view = await render(<Text>Matcher</Text>, { width: 160, height: 60 });
    await (expect(view) as unknown as { toMatchImageSnapshot(file: string): Promise<void> }).toMatchImageSnapshot(join(snapshots, "matcher.png"));
  });
});
