import { afterEach, describe, expect, test } from "bun:test";
import { Column, Text, Window } from "@tarve/core";
import { cleanup, render, type RenderResult } from "@tarve/test";
import { GridView, gridIndexAt, gridItemsIn, gridLayout, gridMove, type GridKey, type GridViewProps } from "../index";

afterEach(cleanup);

interface Photo { id: number; name: string }
const photos = (count: number): Photo[] => Array.from({ length: count }, (_, index) => ({ id: index, name: `Photo ${index}` }));
const HUNDRED_THOUSAND = photos(100_000);

function grid(props: Partial<GridViewProps<Photo>> = {}) {
  return (
    <GridView<Photo> id="g" label="Photos" items={HUNDRED_THOUSAND} itemKey={photo => photo.id} itemLabel={photo => photo.name}
      itemWidth={100} itemHeight={80} gap={8} height={400} renderItem={photo => <Text>{photo.name}</Text>} {...props} />
  );
}

const cells = (view: RenderResult) => view.elements().filter(element => element.role === "gridcell");
const activeDescendant = (view: RenderResult) => view.element("g")!.node.aria?.activeDescendant;

async function pointer(view: RenderResult, type: "pointerDown" | "pointerUp", id: string, modifiers: { ctrlKey?: boolean; shiftKey?: boolean } = {}) {
  const area = (await view.box("g-viewport"))!;
  const cell = (await view.box(id))!;
  const windowX = cell.x + cell.width / 2, windowY = cell.y + cell.height / 2;
  await view.fireEvent.native({
    type, id: "g-viewport", x: windowX - area.x, y: windowY - area.y, windowX, windowY, button: 0, clickCount: 1, pointerType: "mouse",
    pressure: type === "pointerDown" ? 0.5 : 0, tiltX: 0, tiltY: 0, twist: 0, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...modifiers,
  });
}

/** A move of the captured pointer to `y` in the viewport (below or above it while dragging past its edge). */
async function dragTo(view: RenderResult, x: number, y: number) {
  await view.fireEvent.native({ type: "pointerMove", id: "g-viewport", x, y });
}

/** How far native has scrolled the grid's rows. */
async function nativeScroll(view: RenderResult): Promise<number> {
  return (await view.app.inspect()).nodes.find(node => node.id === "g-rows")!.scrollY!;
}

/** Whether native shows the item whole inside the grid's viewport. */
async function inView(view: RenderResult, id: string): Promise<boolean> {
  const area = (await view.box("g-viewport"))!, cell = await view.box(id);
  return cell !== undefined && cell.y >= area.y - 0.5 && cell.y + cell.height <= area.y + area.height + 0.5;
}

/** A finger's tap `dx`, `dy` into an item's box, hit tested natively. */
async function tapIn(view: RenderResult, id: string, dx: number, dy: number) {
  const cell = (await view.box(id))!;
  await view.fireEvent.tap({ x: cell.x + dx, y: cell.y + dy });
}

describe("GridView layout", () => {
  test("fits as many columns as the width holds and finds items by point", () => {
    const layout = gridLayout(640, 100, { itemWidth: 100, itemHeight: 80, gap: 8 });
    // 6 × 100 + 5 × 8 = 640.
    expect(layout.columns).toBe(6);
    expect(layout.cellWidth).toBe(100);
    expect(layout.rows).toBe(17);
    expect(gridIndexAt(layout, 50, 40)).toBe(0);
    expect(gridIndexAt(layout, 104, 40)).toBe(-1);
    expect(gridIndexAt(layout, 160, 88 + 40)).toBe(7);
    // Right to left, the first column is at the right edge.
    expect(gridIndexAt(layout, 600, 40, true)).toBe(0);
    expect(gridItemsIn(layout, 50, 40, 160, 130)).toEqual([0, 1, 6, 7]);
    expect(gridItemsIn(layout, 590, 40, 480, 130, true)).toEqual([0, 1, 6, 7]);
  });

  test("keys move by item, row, row end, page and to either end, never past the last item", () => {
    const layout = gridLayout(640, 20, { itemWidth: 100, itemHeight: 80, gap: 8 });
    expect(gridMove(0, "ArrowLeft", layout, 3)).toBe(0);
    expect(gridMove(5, "ArrowRight", layout, 3)).toBe(6);
    expect(gridMove(8, "ArrowUp", layout, 3)).toBe(2);
    expect(gridMove(2, "ArrowUp", layout, 3)).toBe(2);
    expect(gridMove(15, "ArrowDown", layout, 3)).toBe(19);
    expect(gridMove(19, "ArrowDown", layout, 3)).toBe(19);
    expect(gridMove(8, "Home", layout, 3)).toBe(6);
    expect(gridMove(18, "End", layout, 3)).toBe(19);
    expect(gridMove(8, "ModHome", layout, 3)).toBe(0);
    expect(gridMove(8, "ModEnd", layout, 3)).toBe(19);
    expect(gridMove(1, "PageDown", layout, 2)).toBe(13);
    expect(gridMove(13, "PageUp", layout, 5)).toBe(1);
  });
});

describe("GridView", () => {
  test("mounts only the rows in view of a hundred thousand items, also after scrolling", async () => {
    const scrolls: number[] = [];
    const view = await render(grid({ onScroll: offset => scrolls.push(offset) }), { width: 640, height: 480 });
    const root = view.getByRole("grid", { name: "Photos" });
    // ARIA's grid structure, rows in a row group: the scroll area holding them is no list.
    const firstCell = cells(view)[0]!;
    expect(firstCell.parent?.role).toBe("row");
    expect(firstCell.parent?.closest(element => element.role === "rowgroup")).toBeDefined();
    expect(firstCell.closest(element => element.role === "virtualList")).toBeUndefined();
    const columns = Number(root.node.aria?.colCount);
    expect(columns).toBeGreaterThan(1);
    expect(root.node.aria?.rowCount).toBe(Math.ceil(100_000 / columns));
    const mounted = cells(view).length;
    expect(mounted).toBeLessThanOrEqual(columns * 10);
    expect(cells(view)[0]!.name).toBe("Photo 0");
    await view.fireEvent.scroll(root, 88 * 500);
    expect(scrolls.length).toBeGreaterThan(0);
    const after = cells(view);
    expect(after.length).toBeLessThanOrEqual(columns * 12);
    expect(after.some(cell => cell.name === "Photo 0")).toBe(false);
    expect(after.some(cell => cell.name === `Photo ${500 * columns}`)).toBe(true);
  });

  test("the arrows move the active item, selecting it in single mode, and scroll it into view", async () => {
    const selections: GridKey[][] = [];
    const activated: number[] = [];
    const view = await render(grid({ onSelectionChange: keys => selections.push(keys), onItemActivate: (_, index) => activated.push(index) }), { width: 640, height: 480 });
    const columns = Number(view.element("g")!.node.aria?.colCount);
    await view.fireEvent.key("ArrowRight", "g");
    expect(activeDescendant(view)).toBe("g-item-1");
    expect(view.element("g-item-1")!.selected).toBe(true);
    await view.fireEvent.key("ArrowDown");
    expect(activeDescendant(view)).toBe(`g-item-${1 + columns}`);
    await view.fireEvent.key("End");
    expect(activeDescendant(view)).toBe(`g-item-${2 * columns - 1}`);
    await view.fireEvent.key("ModEnd");
    expect(activeDescendant(view)).toBe("g-item-99999");
    expect(view.element("g-item-99999")!.selected).toBe(true);
    expect(await inView(view, "g-item-99999")).toBe(true);
    await view.fireEvent.key("Enter");
    expect(activated).toEqual([99_999]);
    await view.fireEvent.key("ModHome");
    expect(activeDescendant(view)).toBe("g-item-0");
    expect(await inView(view, "g-item-0")).toBe(true);
    expect(await nativeScroll(view)).toBe(0);
    expect(selections.map(keys => keys.join())).toEqual(["1", String(1 + columns), String(2 * columns - 1), "99999", "0"]);
    // Ctrl/Cmd with an arrow moves without selecting.
    await view.fireEvent.key("WordRight");
    expect(activeDescendant(view)).toBe("g-item-1");
    expect(view.element("g-item-0")!.selected).toBe(true);
  });

  test("the rows scroll as the arrows and Page Down move past the viewport's edge, the active item shown whole", async () => {
    const scrolls: number[] = [];
    const view = await render(grid({ items: photos(1_000), height: 300, onScroll: offset => scrolls.push(offset) }), { width: 640, height: 480 });
    await view.fireEvent.key("ArrowRight", "g");
    for (let step = 0; step < 6; step++) await view.fireEvent.key("ArrowDown");
    // Row 6 (88 px rows) ends at 6 × 88 + 80: the least scroll that shows it in 300 px.
    expect(await nativeScroll(view)).toBe(6 * 88 + 80 - 300);
    expect(scrolls.at(-1)).toBe(6 * 88 + 80 - 300);
    expect(await inView(view, activeDescendant(view) as string)).toBe(true);
    // Three rows a page: row 15.
    for (let page = 0; page < 3; page++) await view.fireEvent.key("PageDown");
    expect(await nativeScroll(view)).toBe(15 * 88 + 80 - 300);
    expect(await inView(view, activeDescendant(view) as string)).toBe(true);
  });

  test("a key that keeps the active item at an edge still brings it back after the rows scrolled away", async () => {
    const view = await render(grid({ items: photos(1_000), height: 300 }), { width: 640, height: 480 });
    const root = view.getByRole("grid");
    const columns = Number(view.element("g")!.node.aria?.colCount);
    const rowEnd = `g-item-${columns - 1}`;
    await view.fireEvent.key("ModHome", "g");
    const steps: [string, string, number][] = [
      ["ModHome", "g-item-0", 2000], ["ArrowUp", "g-item-0", 2000], ["Home", "g-item-0", 2000],
      ["End", rowEnd, 0], ["End", rowEnd, 2000], ["ModEnd", "g-item-999", 0], ["ModEnd", "g-item-999", -1e9],
    ];
    for (const [key, item, away] of steps) {
      if (away !== 0) {
        await view.fireEvent.scroll(root, away);
        expect(view.element(item)).toBeUndefined();
      }
      await view.fireEvent.key(key);
      expect(activeDescendant(view)).toBe(item);
      expect(await inView(view, item)).toBe(true);
    }
  });

  test("multiple selection: Space toggles, Shift with a move extends, Ctrl/Cmd+A selects all", async () => {
    let last: GridKey[] = [];
    const view = await render(grid({ items: photos(40), selectionMode: "multiple", onSelectionChange: keys => { last = keys; } }), { width: 640, height: 480 });
    expect(view.element("g")!.node.aria?.multiselectable).toBe(true);
    await view.fireEvent.key("Space", "g");
    expect(last).toEqual([0]);
    await view.fireEvent.key("ShiftArrowRight");
    await view.fireEvent.key("ShiftArrowRight");
    expect(last).toEqual([0, 1, 2]);
    await view.fireEvent.key("ArrowRight");
    expect(last).toEqual([0, 1, 2]);
    await view.fireEvent.key("Space");
    expect(last).toEqual([0, 1, 2, 3]);
    await view.fireEvent.key("Space");
    expect(last).toEqual([0, 1, 2]);
    await view.fireEvent.key("SelectAll");
    expect(last).toHaveLength(40);
  });

  test("pointer: a click selects, Ctrl toggles, Shift extends, a drag draws a selection rectangle", async () => {
    let last: GridKey[] = [];
    const view = await render(grid({ items: photos(40), selectionMode: "multiple", onSelectionChange: keys => { last = keys; } }), { width: 640, height: 480 });
    const columns = Number(view.element("g")!.node.aria?.colCount);
    await view.fireEvent.click("g-item-2");
    expect(last).toEqual([2]);
    expect(activeDescendant(view)).toBe("g-item-2");
    await pointer(view, "pointerDown", "g-item-4", { ctrlKey: true });
    await pointer(view, "pointerUp", "g-item-4", { ctrlKey: true });
    expect(last).toEqual([2, 4]);
    // Shift selects from the anchor (the item last clicked) instead; Ctrl+Shift adds that range.
    await pointer(view, "pointerDown", "g-item-5", { shiftKey: true });
    await pointer(view, "pointerUp", "g-item-5", { shiftKey: true });
    expect(last).toEqual([4, 5]);
    await pointer(view, "pointerDown", "g-item-1", { ctrlKey: true });
    await pointer(view, "pointerDown", "g-item-3", { ctrlKey: true, shiftKey: true });
    expect([...last].sort((a, b) => Number(a) - Number(b))).toEqual([1, 2, 3, 4, 5]);

    // From item 0 to the middle of the item below item 1: the rectangle touches 0, 1 and the two below.
    await pointer(view, "pointerDown", "g-item-0");
    expect(last).toEqual([0]);
    const area = (await view.box("g-viewport"))!;
    const target = (await view.box(`g-item-${columns + 1}`))!;
    await dragTo(view, target.x + target.width / 2 - area.x, target.y + target.height / 2 - area.y);
    expect([...last].sort((a, b) => Number(a) - Number(b))).toEqual([0, 1, columns, columns + 1]);
    await pointer(view, "pointerUp", `g-item-${columns + 1}`);
    // The drag ended: moving no longer selects.
    await dragTo(view, 1, 1);
    expect(last).toHaveLength(4);
  });

  test("a drag past the bottom scrolls on, selecting rows never mounted, its band kept inside the viewport", async () => {
    let last: GridKey[] = [];
    const view = await render(grid({ selectionMode: "multiple", onSelectionChange: keys => { last = keys; } }), { width: 640, height: 480 });
    const columns = Number(view.element("g")!.node.aria?.colCount);
    const area = (await view.box("g-viewport"))!;
    const start = (await view.box("g-item-0"))!;
    const x = start.x + start.width / 2 - area.x;
    await pointer(view, "pointerDown", "g-item-0");
    // 2,000 px below the viewport: the grid scrolls that far and the band reaches row 27 (88 px rows).
    await dragTo(view, x, area.height + 2000);
    expect(view.element(`g-item-${27 * columns}`)).toBeDefined();
    expect(last).toHaveLength(28);
    expect(last.at(-1)).toBe(27 * columns);
    expect(await nativeScroll(view)).toBe(2000);
    // Row 26 sits whole above the viewport's bottom edge.
    expect(await inView(view, `g-item-${26 * columns}`)).toBe(true);
    // Back up inside the viewport: the band's top (where the press was) has scrolled out of view.
    await dragTo(view, x, 300);
    expect(last).toHaveLength(27);
    const band = (await view.box("g-band"))!;
    expect(band.y).toBeCloseTo(area.y, 0);
    expect(band.y + band.height).toBeCloseTo(area.y + 300, 0);
    await pointer(view, "pointerUp", `g-item-${26 * columns}`);
    expect(view.element("g-band")).toBeUndefined();
  });

  test("after a wheel turn to the end, a press finds the item under it and onScroll reports one end", async () => {
    let last: GridKey[] = [];
    const scrolls: [number, number][] = [];
    const view = await render(grid({ onSelectionChange: keys => { last = keys; }, onScroll: (offset, max) => scrolls.push([offset, max]) }), { width: 640, height: 480 });
    await view.fireEvent.scroll(view.getByRole("grid"), 1e9);
    const [offset, max] = scrolls.at(-1)!;
    expect(offset).toBe(max);
    expect(new Set(scrolls.map(([, each]) => each)).size).toBe(1);
    // The last row starts at item 99,996 (6 columns); 3 px under its top is inside it.
    await tapIn(view, "g-item-99996", 50, 3);
    expect(last).toEqual([99_996]);
  });

  test("the grid's own padding is outside its items: a press near an item's corner selects it", async () => {
    let last: GridKey[] = [];
    const view = await render(grid({ items: photos(100), style: { padding: 20 }, onSelectionChange: keys => { last = keys; } }), { width: 640, height: 480 });
    const cell = (await view.box("g-item-7"))!;
    await tapIn(view, "g-item-7", cell.width - 4, cell.height - 4);
    expect(last).toEqual([7]);
    await tapIn(view, "g-item-0", 4, 4);
    expect(last).toEqual([0]);
  });

  test("a double click activates; a finger's tap selects", async () => {
    const activated: number[] = [];
    let last: GridKey[] = [];
    const view = await render(grid({ items: photos(40), onItemActivate: (_, index) => activated.push(index), onSelectionChange: keys => { last = keys; } }), { width: 640, height: 480 });
    await view.fireEvent.doubleClick("g-item-3");
    expect(activated).toEqual([3]);
    await view.fireEvent.tap("g-item-7");
    expect(last).toEqual([7]);
  });

  test("right to left, the first item is on the right and the arrows follow what they show", async () => {
    let last: GridKey[] = [];
    const view = await render(
      <Window width={640} height={480}><Column style={{ textDirection: "rtl" }}>{grid({ items: photos(40), onSelectionChange: keys => { last = keys; } })}</Column></Window>,
    );
    const first = (await view.box("g-item-0"))!, second = (await view.box("g-item-1"))!;
    expect(first.x).toBeGreaterThan(second.x);
    await view.fireEvent.click("g-item-1");
    expect(last).toEqual([1]);
    await view.fireEvent.key("ArrowLeft");
    expect(last).toEqual([2]);
    await view.fireEvent.key("ArrowRight");
    expect(last).toEqual([1]);
  });

  test("controlled selection shows the owner's keys", async () => {
    const asked: GridKey[][] = [];
    const view = await render(grid({ items: photos(10), selectedKeys: [3], onSelectionChange: keys => asked.push(keys) }), { width: 640, height: 480 });
    await view.fireEvent.click("g-item-5");
    expect(asked).toEqual([[5]]);
    expect(view.element("g-item-5")!.selected).toBe(false);
    expect(view.element("g-item-3")!.selected).toBe(true);
  });

  test("an empty grid says so", async () => {
    const view = await render(grid({ items: [], empty: "Nothing here" }));
    expect(view.getByText("Nothing here")).toBeDefined();
  });
});
