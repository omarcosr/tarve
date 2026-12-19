import { afterEach, describe, expect, test } from "bun:test";
import { Button, Column, Icon, Window, darkTheme, lightTheme } from "@tarve/core";
import { cleanup, render, type RenderResult } from "@tarve/test";
import { SplitButton, Toolbar, type ToolbarItem } from "../index";

afterEach(cleanup);

const focused = async (view: RenderResult) => (await view.app.inspect()).focused;

function formatting(log: string[], extra: Partial<Record<string, unknown>> = {}): ToolbarItem[] {
  return [
    { type: "group", key: "style", label: "Text style", items: [
      { type: "toggle", key: "bold", label: "Bold", icon: <Icon name="star" size={14} />, shortcut: "Ctrl+B", onPressedChange: pressed => log.push(`bold:${pressed}`) },
      { type: "toggle", key: "italic", label: "Italic", pressed: extra.italic as boolean | undefined, onPressedChange: pressed => log.push(`italic:${pressed}`) },
    ] },
    { type: "separator", key: "s1" },
    { type: "button", key: "undo", label: "Undo", onClick: () => log.push("undo") },
    { type: "menu", key: "insert", label: "Insert", onSelect: value => log.push(`insert:${value}`), items: [
      { value: "image", label: "Image" },
      { value: "table", label: "Table" },
      { type: "separator" },
      { value: "link", label: "Link", onSelect: () => log.push("link") },
    ] },
    { type: "split", key: "save", label: "Save", onClick: () => log.push("save"), onSelect: value => log.push(`save:${value}`), items: [
      { value: "as", label: "Save as…" },
      { value: "copy", label: "Save a copy" },
    ] },
  ];
}

describe("Toolbar", () => {
  test("is one toolbar whose controls the arrows rove between, mirrored right to left", async () => {
    const log: string[] = [];
    const view = await render(<Column><Toolbar id="tb" label="Formatting" items={formatting(log)} /><Button id="after">After</Button></Column>);
    const toolbar = view.getByRole("toolbar", { name: "Formatting" });
    expect(toolbar.node.aria?.orientation).toBe("horizontal");
    expect(view.getByRole("group", { name: "Text style" })).toBeDefined();
    expect(view.getByRole("separator")).toBeDefined();
    expect(view.getByRole("button", { name: "Bold" }).node.aria?.keyShortcuts).toBe("Ctrl+B");
    await view.fireEvent.key("ArrowRight", "tb-bold");
    expect(await focused(view)).toBe("tb-italic");
    await view.fireEvent.key("ArrowRight");
    expect(await focused(view)).toBe("tb-undo");
    await view.fireEvent.key("End");
    expect(await focused(view)).toBe("tb-save-menu-button");
    await view.fireEvent.key("Home");
    expect(await focused(view)).toBe("tb-bold");
    // One Tab stop: Tab leaves the toolbar from any of its controls.
    await view.fireEvent.key("ArrowRight");
    await view.fireEvent.key("Tab");
    expect(await focused(view)).toBe("after");

    const rtl = await render(
      <Window width={640} height={200}><Column style={{ textDirection: "rtl" }}><Toolbar id="rt" label="Formatting" items={formatting([])} /></Column></Window>,
    );
    await rtl.fireEvent.key("ArrowLeft", "rt-bold");
    expect(await focused(rtl)).toBe("rt-italic");
  });

  test("toggle buttons are pressed buttons, kept inside or controlled", async () => {
    const log: string[] = [];
    const view = await render(() => <Toolbar id="tb" label="Formatting" items={formatting(log, { italic: false })} />);
    const bold = view.getByRole("button", { name: "Bold" });
    expect(bold.pressed).toBe(false);
    await view.fireEvent.click(bold);
    expect(bold.pressed).toBe(true);
    await view.fireEvent.key("Space", bold);
    expect(bold.pressed).toBe(false);
    // Controlled: the owner did not turn it on, so it stays off.
    const italic = view.getByRole("button", { name: "Italic" });
    await view.fireEvent.click(italic);
    expect(italic.pressed).toBe(false);
    expect(log).toEqual(["bold:true", "bold:false", "italic:true"]);
  });

  test("a menu button opens on ArrowDown at its first item, on ArrowUp at its last, and gives focus back on Escape", async () => {
    const log: string[] = [];
    const view = await render(<Toolbar id="tb" label="Formatting" items={formatting(log)} />);
    const insert = view.getByRole("button", { name: "Insert" });
    expect(insert.expanded).toBe(false);
    expect(insert.node.aria?.hasPopup).toBe("menu");
    await view.fireEvent.key("ArrowDown", insert);
    expect(insert.expanded).toBe(true);
    expect(view.getByRole("menu", { name: "Insert" })).toBeDefined();
    expect(await focused(view)).toBe("tb-insert-menu-image");
    await view.fireEvent.key("ArrowDown");
    expect(await focused(view)).toBe("tb-insert-menu-table");
    await view.fireEvent.key("Escape");
    expect(view.queryByRole("menu")).toBeNull();
    expect(await focused(view)).toBe("tb-insert");

    await view.fireEvent.key("ArrowUp", insert);
    expect(await focused(view)).toBe("tb-insert-menu-link");
    await view.fireEvent.key("Enter");
    expect(log).toEqual(["link", "insert:link"]);
    expect(view.queryByRole("menu")).toBeNull();
    expect(await focused(view)).toBe("tb-insert");
  });

  test("vertical: Up and Down move past menu buttons, which open with Enter or Space", async () => {
    const log: string[] = [];
    const items = formatting(log).filter(item => item.type !== "group");
    const view = await render(<Column style={{ height: 400 }}><Toolbar id="tb" label="Tools" orientation="vertical" items={items} /></Column>);
    expect(view.getByRole("toolbar", { name: "Tools" }).node.aria?.orientation).toBe("vertical");
    await view.fireEvent.key("ArrowDown", "tb-undo");
    expect(await focused(view)).toBe("tb-insert");
    await view.fireEvent.key("ArrowDown");
    expect(await focused(view)).toBe("tb-save");
    await view.fireEvent.key("ArrowDown");
    expect(await focused(view)).toBe("tb-save-menu-button");
    await view.fireEvent.key("ArrowUp");
    await view.fireEvent.key("ArrowUp");
    expect(await focused(view)).toBe("tb-insert");
    expect(view.queryByRole("menu")).toBeNull();
    const insert = view.getByRole("button", { name: "Insert" });
    expect(insert.expanded).toBe(false);
    await view.fireEvent.key("Enter");
    expect(insert.expanded).toBe(true);
    expect(await focused(view)).toBe("tb-insert-menu-image");
    await view.fireEvent.key("Escape");
    expect(await focused(view)).toBe("tb-insert");
    await view.fireEvent.key("Space", "tb-save-menu-button");
    expect(view.getByRole("button", { name: "More options for Save" }).expanded).toBe(true);
    expect(await focused(view)).toBe("tb-save-menu-as");
  });

  test("Tab out of an open menu closes it", async () => {
    const view = await render(<Column><Toolbar id="tb" label="Formatting" items={formatting([])} /><Button id="after">After</Button></Column>);
    const insert = view.getByRole("button", { name: "Insert" });
    await view.fireEvent.key("ArrowDown", insert);
    expect(await focused(view)).toBe("tb-insert-menu-image");
    await view.fireEvent.key("Tab");
    expect(view.queryByRole("menu")).toBeNull();
    expect(insert.expanded).toBe(false);
    expect(await focused(view)).not.toMatch(/^tb-insert-menu/);

    const arrow = view.getByRole("button", { name: "More options for Save" });
    await view.fireEvent.key("ArrowDown", arrow);
    await view.fireEvent.key("ShiftTab");
    expect(view.queryByRole("menu")).toBeNull();
    expect(arrow.expanded).toBe(false);
  });

  test("a press on a disabled item, a separator or the menu's padding keeps it open, focus in it", async () => {
    const items: ToolbarItem[] = [{ type: "menu", key: "m", label: "Menu", items: [
      { value: "x", label: "X" }, { type: "separator" }, { value: "d", label: "Disabled", disabled: true }, { value: "y", label: "Y" },
    ] }];
    const view = await render(<Column><Toolbar id="tb" label="Tools" items={items} /><Button id="after">After</Button></Column>);
    const pressAt = async (x: number, y: number) => {
      view.app.debug({ type: "input", action: "move", x, y });
      view.app.debug({ type: "input", action: "down", clickCount: 1 });
      view.app.debug({ type: "input", action: "up" });
      await view.settle();
    };
    await view.fireEvent.key("ArrowDown", "tb-m");
    expect(await focused(view)).toBe("tb-m-menu-x");
    // Its top padding, away from the rounded corners.
    const menu = (await view.box("tb-m-menu"))!;
    await pressAt(menu.x + menu.width / 2, menu.y + 2);
    expect(view.queryByRole("menu")).not.toBeNull();
    expect(await focused(view)).toBe("tb-m-menu-x");
    await view.fireEvent.click("tb-m-menu-d");
    expect(view.queryByRole("menu")).not.toBeNull();
    expect(await focused(view)).toBe("tb-m-menu-x");
    const x = (await view.box("tb-m-menu-x"))!, disabled = (await view.box("tb-m-menu-d"))!;
    await pressAt(x.x + 20, (x.y + x.height + disabled.y) / 2);
    expect(view.queryByRole("menu")).not.toBeNull();
    expect(await focused(view)).toBe("tb-m-menu-x");
  });

  test("a split button runs its action and opens its menu from its arrow", async () => {
    const log: string[] = [];
    const view = await render(<Toolbar id="tb" label="Formatting" items={formatting(log)} />);
    await view.fireEvent.click(view.getByRole("button", { name: "Save" }));
    const arrow = view.getByRole("button", { name: "More options for Save" });
    await view.fireEvent.click(arrow);
    expect(arrow.expanded).toBe(true);
    await view.fireEvent.click(view.getByRole("menuitem", { name: "Save a copy" }));
    expect(log).toEqual(["save", "save:copy"]);
    expect(arrow.expanded).toBe(false);
  });

  test("items that do not fit move into the More menu and come back as it grows", async () => {
    const log: string[] = [];
    let width = 640;
    const view = await render(() => (
      <Window width={700} height={300}><Column padding={8}><Toolbar id="tb" label="Formatting" items={formatting(log)} style={{ width }} /></Column></Window>
    ));
    expect(view.queryByRole("button", { name: "More" })).toBeNull();
    width = 150;
    await view.rerender();
    await view.settle();
    const more = view.getByRole("button", { name: "More" });
    expect(view.element("tb-undo")!.displayNone).toBe(true);
    expect(view.element("tb-bold")!.displayNone).toBe(false);
    await view.fireEvent.click(more);
    const menu = view.getByRole("menu", { name: "More" });
    const items = menu.descendants().filter(element => element.role === "menuitem").map(element => element.name);
    expect(items).toContain("Undo");
    expect(items).toContain("Image");
    expect(items).toContain("Save a copy");
    await view.fireEvent.click(view.getByRole("menuitem", { name: "Undo" }));
    expect(log).toEqual(["undo"]);
    width = 640;
    await view.rerender();
    await view.settle();
    expect(view.queryByRole("button", { name: "More" })).toBeNull();
    expect(view.element("tb-undo")!.displayNone).toBe(false);
  });

  test("draws in the window's theme", async () => {
    const luminance = async (theme: "light" | "dark") => {
      const view = await render(<Toolbar id="tb" label="Formatting" items={formatting([])} />, { theme: theme === "dark" ? darkTheme : lightTheme });
      const box = (await view.box("tb"))!;
      const { width, rgba } = view.pixels();
      const at = (Math.round(box.y + 3) * width + Math.round(box.x + box.width - 3)) * 4;
      view.unmount();
      return (rgba[at]! + rgba[at + 1]! + rgba[at + 2]!) / 3;
    };
    expect(await luminance("light")).toBeGreaterThan(200);
    expect(await luminance("dark")).toBeLessThan(60);
  });

  test("controls are a finger's size on a coarse pointer", async () => {
    const view = await render(<Toolbar id="tb" label="Formatting" items={formatting([])} />);
    expect((await view.box("tb-undo"))!.height).toBeLessThan(44);
    await view.fireEvent.native({ type: "environment", fontScale: 1, reducedMotion: false, pointer: "coarse", highContrast: false });
    expect((await view.box("tb-undo"))!.height).toBeGreaterThanOrEqual(44);
    expect((await view.box("tb-save-menu-button"))!.width).toBeGreaterThanOrEqual(44);
  });
});

describe("SplitButton", () => {
  test("the main part acts, the arrow is a menu button kept inside or controlled", async () => {
    const log: string[] = [];
    const view = await render(
      <SplitButton id="send" label="Send" onClick={() => log.push("send")} onOpenChange={open => log.push(`open:${open}`)} onSelect={value => log.push(value)} items={[
        { value: "later", label: "Send later" },
        { value: "draft", label: "Save draft", disabled: true },
      ]} />,
    );
    expect(view.getByRole("group", { name: "Send" })).toBeDefined();
    await view.fireEvent.key("Enter", "send");
    const arrow = view.getByRole("button", { name: "More options for Send" });
    await view.fireEvent.key("ArrowDown", arrow);
    expect(arrow.expanded).toBe(true);
    expect(await focused(view)).toBe("send-menu-later");
    expect(view.getByRole("menuitem", { name: "Save draft" }).disabled).toBe(true);
    await view.fireEvent.key("Enter");
    expect(log).toEqual(["send", "open:true", "later", "open:false"]);
    expect(await focused(view)).toBe("send-menu-button");

    const controlled: boolean[] = [];
    const fixed = await render(<SplitButton id="pin" label="Pin" open={false} onOpenChange={open => controlled.push(open)} items={[{ value: "a", label: "A" }]} />);
    await fixed.fireEvent.click(fixed.getByRole("button", { name: "More options for Pin" }));
    expect(controlled).toEqual([true]);
    expect(fixed.queryByRole("menu")).toBeNull();
  });

  test("controlled, each opening and closing is told once: by Tab out or by a choice", async () => {
    const told: boolean[] = [];
    let open = false;
    const view = await render(() => <Column>
      <SplitButton id="sp" label="Save" items={[{ value: "as", label: "Save as" }]} open={open} onOpenChange={next => { told.push(next); open = next; }} />
      <Button id="after">After</Button>
    </Column>);
    await view.fireEvent.key("ArrowDown", "sp-menu-button");
    await view.fireEvent.key("Tab");
    expect(told).toEqual([true, false]);
    await view.fireEvent.key("ArrowDown", "sp-menu-button");
    await view.fireEvent.key("Enter");
    expect(told).toEqual([true, false, true, false]);
    expect(view.queryByRole("menu")).toBeNull();
  });
});
