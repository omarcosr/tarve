import { describe, expect, test } from "bun:test";
import { Text, Window } from "./components";
import { VirtualList, revealFixedItem } from "./virtual-list";
import { compileTree } from "./reconciler";

describe("fixed-height VirtualList", () => {
  test("revealFixedItem scrolls the least that shows an item below the header, and not at all for one in view", () => {
    const scrolls: [number, number, string][] = [];
    // 100 rows of 20 px under a 30 px header in a 100 px viewport: 2030 px, 1930 px of scroll.
    const reveal = (index: number, offset: number) => revealFixedItem(100, index, {
      itemHeight: 20, height: 100, offset, headerHeight: 30, onScroll: (next, max, info) => scrolls.push([next, max, info.source]),
    });
    // Row 10 spans 230..250 of the content: its bottom at the viewport's.
    reveal(10, 0);
    // Row 3 spans 90..110: its top under the header, which covers the viewport's first 30 px.
    reveal(3, 150);
    // Rows 3 to 5 show whole at 60 (under the header the viewport holds 90..160).
    reveal(3, 60);
    reveal(5, 60);
    // An offset past the end counts as the end.
    reveal(99, 5000);
    expect(scrolls).toEqual([[150, 1930, "program"], [60, 1930, "program"]]);
  });

  test("an item kept mounted renders, parked out of sight, while the list scrolls it out of view, and once while in view", () => {
    const ids = (offset: number, keepMounted?: number) => [...compileTree(<Window>
      <VirtualList items={Array.from({ length: 100 }, (_, index) => index)} itemHeight={20} height={100} offset={offset} overscan={0}
        {...(keepMounted === undefined ? {} : { keepMounted })} onScroll={() => {}} renderItem={index => <Text id={`item-${index}`}>{index}</Text>} />
    </Window>).nodes.keys()].filter(id => id.startsWith("item-"));
    expect(ids(400)).toEqual(["item-20", "item-21", "item-22", "item-23", "item-24"]);
    expect(ids(400, 3)).toEqual(["item-20", "item-21", "item-22", "item-23", "item-24", "item-3"]);
    expect(ids(0, 3)).toEqual(["item-0", "item-1", "item-2", "item-3", "item-4"]);
    // An index the items no longer hold keeps nothing.
    expect(ids(400, 100)).toEqual(["item-20", "item-21", "item-22", "item-23", "item-24"]);
  });

  test("contentWidth takes a nonnegative width only", () => {
    const list = (contentWidth: number) => compileTree(<Window>
      <VirtualList items={[1]} itemHeight={20} height={100} offset={0} contentWidth={contentWidth} onScroll={() => {}} renderItem={index => <Text>{index}</Text>} />
    </Window>);
    for (const width of [-1, Number.NaN, Number.POSITIVE_INFINITY]) expect(() => list(width)).toThrow("contentWidth");
    expect(() => list(0)).not.toThrow();
  });
});
