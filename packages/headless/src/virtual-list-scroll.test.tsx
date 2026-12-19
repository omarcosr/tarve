import { describe, expect, test } from "bun:test";
import { Button, Column, Text, View, VirtualList, Window, type ElementHandle, type ScrollInfo } from "@tarve/core";
import { createHeadlessApp, type HeadlessApp } from "./index";

const items = Array.from({ length: 1_000 }, (_, index) => index);
const kinds = ["fixed", "variable", "windowed"] as const;
type Kind = typeof kinds[number];

/** A 100 px list of 20 px rows of each kind, scrolled by its owner through `ref`. */
function list(kind: Kind, offset: number, onScroll: (next: number, max: number, info: ScrollInfo) => void, ref?: (handle: ElementHandle | null) => void) {
  const common = { id: "list", height: 100, onScroll, ref, renderItem: (item: number) => <View style={{ height: 20 }}><Text>{item}</Text></View> };
  return kind === "fixed"
    ? <VirtualList {...common} items={items} itemHeight={20} overscan={0} offset={offset} />
    : kind === "variable"
      ? <VirtualList {...common} items={items} estimatedItemHeight={20} keyForItem={item => item} overscan={0} offset={offset} />
      : <VirtualList {...common} items={items.slice(0, 150)} itemCount={items.length} windowStart={0} estimatedItemHeight={20} keyForItem={item => item} offset={offset} />;
}

async function center(app: HeadlessApp, id: string) {
  const box = (await app.inspect()).nodes.find(node => node.id === id)!;
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

async function scrollOf(app: HeadlessApp): Promise<number> {
  return (await app.inspect()).nodes.find(node => node.id === "list")!.scrollY!;
}

/** The user's wheel over the list, `settle` false for a burst the app takes in one go. */
async function wheel(app: HeadlessApp, deltaY: number, settle = true) {
  app.debug({ type: "input", action: "move", ...await center(app, "list") });
  app.debug({ type: "input", action: "wheel", deltaY });
  if (settle) await app.settle();
}

describe("VirtualList scrolling", () => {
  for (const kind of kinds) {
    test(`a ${kind} list opens at its offset and stays where the user scrolls it, whenever its owner applies onScroll`, async () => {
      let offset = 200;
      let style: "behind" | "queued" | "timeout" = "behind";
      let previous = offset;
      const reports: string[] = [];
      const queued: number[] = [];
      let timeouts = 0;
      let timeoutsRan = () => {};
      const drained = async () => {
        while (timeouts > 0) await new Promise<void>(done => { timeoutsRan = done; });
      };
      const app = await createHeadlessApp(() => <Window width={400} height={300}><Column>{list(kind, offset, (next, _max, info) => {
        reports.push(`${next} ${info.source}`);
        // Past the nine user scrolls the owner stops answering: a scroll loop fails below, not hangs.
        if (reports.length > 9) return;
        if (style === "behind") [offset, previous] = [previous, next];
        else if (style === "queued") queued.push(next);
        else {
          timeouts++;
          setTimeout(() => {
            offset = next;
            app.update();
            if (--timeouts === 0) timeoutsRan();
          }, 0);
        }
      })}</Column></Window>);
      try {
        expect(await scrollOf(app)).toBe(200);
        // One report behind: each render's offset is the scroll before the last.
        for (let turn = 0; turn < 3; turn++) await wheel(app, 100);
        expect(await scrollOf(app)).toBe(500);
        // Late: the owner takes the reports it queued once the user has scrolled on.
        style = "queued";
        for (let turn = 0; turn < 3; turn++) await wheel(app, 100);
        for (const next of queued.splice(0)) {
          offset = next;
          app.update();
          await app.settle();
          expect(await scrollOf(app)).toBe(800);
        }
        // A burst the owner stores each a task later.
        style = "timeout";
        for (let turn = 0; turn < 3; turn++) await wheel(app, 100, false);
        await app.settle();
        await drained();
        await app.settle();
        expect(await scrollOf(app)).toBe(1100);
        // Nothing but the user's own scrolls: no request moved the list.
        expect(reports.every(report => report.endsWith(" user"))).toBe(true);
        expect(reports.length).toBeLessThanOrEqual(9);
      } finally {
        app.close();
      }
    });

    test(`Top scrolls a ${kind} list to its start each time it is pressed, its owner leaving offset alone`, async () => {
      let handle: ElementHandle | null = null;
      const app = await createHeadlessApp(() => <Window width={400} height={300}><Column>
        <Button id="top" onClick={() => handle?.scrollTo({ y: 0 })}>Top</Button>
        {list(kind, 0, () => {}, next => { handle = next; })}
      </Column></Window>);
      try {
        for (let press = 0; press < 2; press++) {
          await wheel(app, 500);
          expect(await scrollOf(app)).toBe(500);
          app.debug({ type: "input", action: "move", ...await center(app, "top") });
          app.debug({ type: "input", action: "down", clickCount: 1 });
          app.debug({ type: "input", action: "up" });
          await app.settle();
          expect(await scrollOf(app)).toBe(0);
        }
      } finally {
        app.close();
      }
    });
  }
});
