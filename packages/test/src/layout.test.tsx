import { afterEach, expect, test } from "bun:test";
import { Column, DataGrid, Pressable, Row, Text, View, VirtualList } from "@tarve/core";
import { cleanup, fireEvent, render } from "./index";

afterEach(cleanup);

const rows = Array.from({ length: 100 }, (_, id) => ({ id, name: `Name ${id}` }));

function colourAt(image: { width: number; rgba: Uint8Array | Uint8ClampedArray }, width: number, x: number, y: number) {
  const scale = image.width / width;
  const at = (Math.round(y * scale) * image.width + Math.round(x * scale)) * 4;
  return [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2]];
}

test("a later absolute overlay paints over a DataGrid and a VirtualList's sticky header and takes their clicks", async () => {
  for (const kind of ["grid", "list"] as const) {
    let overlay = 0;
    const picked: number[] = [];
    const view = await render(() => (
      <View style={{ width: 320, height: 240, background: "#ffffff" }}>
        {kind === "grid"
          ? <DataGrid id="grid" rows={rows} rowKey={(row) => row.id} height={200} rowHeight={30}
              onRowActivate={(row) => picked.push(row.id)} columns={[{ key: "name", header: "Name" }]} />
          : <VirtualList id="list" items={rows} itemHeight={30} height={200} offset={0} onScroll={() => {}} headerHeight={38}
              header={<Row style={{ width: "100%", height: 38, background: "#ffffff" }}><Text>Name</Text></Row>}
              renderItem={(row) => <Pressable onClick={() => picked.push(row.id)} style={{ width: "100%", height: 30 }}><Text>{row.name}</Text></Pressable>} />}
        <Pressable id="overlay" onClick={() => overlay++}
          style={{ position: "absolute", left: 0, top: 0, width: 320, height: 240, background: "#ff0000" }} />
      </View>
    ), { width: 320, height: 240 });
    await fireEvent.click("overlay");
    const image = view.pixels();
    expect({ kind, overlay, picked, header: colourAt(image, 320, 60, 20), row: colourAt(image, 320, 60, 120) })
      .toEqual({ kind, overlay: 1, picked: [], header: [255, 0, 0], row: [255, 0, 0] });
    view.unmount();
  }
});

test("ArrowUp in a scrolled DataGrid shows the row it focuses below the header", async () => {
  let offset = 0;
  const view = await render(() => (
    <DataGrid id="grid" rows={rows} rowKey={(row) => row.id} height={200} rowHeight={30} offset={offset}
      selectionMode="single" onScroll={(value) => (offset = value)}
      columns={[{ key: "name", header: "Name", sortable: true }]} />
  ), { width: 320, height: 240 });
  await fireEvent.scroll("grid-row-2", 300);
  await view.advance(500);
  await fireEvent.key("ArrowUp", "grid-row-10");
  await view.advance(500);
  const focused = (await view.app.inspect()).focused;
  expect(focused).toBe("grid-row-9");
  const [row, header] = [(await view.box("grid-row-9"))!, (await view.box("grid-header"))!];
  expect(row.y).toBeGreaterThanOrEqual(header.y + header.height - 0.5);
});

test("a row focused under a VirtualList's sticky header scrolls out from under it", async () => {
  let offset = 0;
  const items = Array.from({ length: 100 }, (_, index) => index);
  const view = await render(() => (
    <VirtualList id="list" items={items} itemHeight={30} height={200} offset={offset} onScroll={(value) => (offset = value)}
      headerHeight={38} header={<Row id="head" style={{ width: "100%", height: 38, background: "#ffffff" }}><Text>Header</Text></Row>}
      renderItem={(item) => <Pressable id={`row-${item}`} onClick={() => {}} style={{ width: "100%", height: 30 }}><Text>Row {item}</Text></Pressable>} />
  ), { width: 320, height: 240 });
  await fireEvent.scroll("row-2", 300);
  await view.advance(500);
  // Row 9 lies at 308 to 338, under the header stuck from 300 to 338.
  view.app.focus("row-9");
  await view.settle();
  await view.advance(100);
  const [row, head] = [(await view.box("row-9"))!, (await view.box("head"))!];
  expect(row.y).toBeGreaterThanOrEqual(head.y + head.height - 0.5);
});

test("a visibility: hidden span inside text keeps its room and paints nothing", async () => {
  const view = await render(() => (
    <Column style={{ background: "#ffffff", width: 300, height: 60 }}>
      <Text id="t" style={{ fontSize: 30, foreground: "#000000" }}>A<span style={{ visibility: "hidden" }}>WWWWW</span>B</Text>
    </Column>
  ), { width: 300, height: 60 });
  const image = view.pixels();
  const text = (await view.box("t"))!;
  const scale = image.width / 300;
  const dark = (from: number, to: number) => {
    let count = 0;
    for (let y = Math.round(text.y * scale); y < Math.round((text.y + text.height) * scale); y++) {
      for (let x = Math.round((text.x + from) * scale); x < Math.round((text.x + to) * scale); x++) {
        if (image.rgba[(y * image.width + x) * 4]! < 128) count++;
      }
    }
    return count;
  };
  // Five 30px Ws lie between the A and the B: nothing paints there, and the B comes after them.
  expect({ span: dark(25, 150), after: dark(150, 300) > 0 }).toEqual({ span: 0, after: true });
});

test("CSS flex-start lines and items under flex-wrap: wrap-reverse start at the bottom, as in Chrome", async () => {
  const view = await render(() => (
    <Column>
      <div id="w" style={{ display: "flex", flexWrap: "wrap-reverse", alignContent: "flex-start", width: 300, height: 100 }}>
        <div id="a" style={{ width: 120, height: 20 }} />
        <div id="b" style={{ width: 120, height: 20 }} />
        <div id="c" style={{ width: 120, height: 20 }} />
      </div>
      <div id="v" style={{ display: "flex", flexWrap: "wrap-reverse", alignItems: "flex-start", width: 300 }}>
        <div id="p" style={{ width: 100, height: 30 }} />
        <div id="q" style={{ width: 100, height: 10 }} />
      </div>
      <div id="t" className="flex flex-wrap-reverse content-start w-[300px] h-[100px]">
        <div id="t1" style={{ width: 120, height: 20 }} />
        <div id="t2" style={{ width: 120, height: 20 }} />
        <div id="t3" style={{ width: 120, height: 20 }} />
      </div>
    </Column>
  ), { width: 320, height: 300 });
  const [w, v, t] = [(await view.box("w"))!, (await view.box("v"))!, (await view.box("t"))!];
  const ys = await Promise.all(["a", "b", "c"].map(async (id) => (await view.box(id))!.y - w.y));
  expect(ys).toEqual([80, 80, 60]);
  expect((await view.box("q"))!.y - v.y).toBe(20);
  const tailwind = await Promise.all(["t1", "t2", "t3"].map(async (id) => (await view.box(id))!.y - t.y));
  expect(tailwind).toEqual([80, 80, 60]);
});

test("CSS start and end under flex-wrap: wrap-reverse stay at the top and bottom, as in Chrome", async () => {
  const view = await render(() => (
    <Column>
      <div id="w" style={{ display: "flex", flexWrap: "wrap-reverse", alignContent: "start", width: 300, height: 100 }}>
        <div id="a" style={{ width: 120, height: 20 }} />
        <div id="b" style={{ width: 120, height: 20 }} />
        <div id="c" style={{ width: 120, height: 20 }} />
      </div>
      <div id="v" style={{ display: "flex", flexWrap: "wrap-reverse", alignItems: "start", width: 300 }}>
        <div id="p" style={{ width: 100, height: 30 }} />
        <div id="q" style={{ width: 100, height: 10 }} />
        <div id="r" style={{ width: 100, height: 10, alignSelf: "end" }} />
      </div>
    </Column>
  ), { width: 320, height: 300 });
  const [w, v] = [(await view.box("w"))!, (await view.box("v"))!];
  // As Chrome 159 lays out the same boxes.
  const lines = await Promise.all(["a", "b", "c"].map(async (id) => (await view.box(id))!.y - w.y));
  const items = await Promise.all(["q", "r"].map(async (id) => (await view.box(id))!.y - v.y));
  expect({ lines, items }).toEqual({ lines: [20, 20, 0], items: [0, 20] });
});
