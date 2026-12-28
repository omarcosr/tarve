import { describe, expect, test } from "bun:test";
import { extendTailwind, tw } from "./tailwind";
import { jsx } from "./jsx-runtime";
import { compileTree } from "./reconciler";
import { Window, View } from "./components";
import { darkTheme, lightTheme, theme } from "./theme";
import type { GradientSide, Style } from "./protocol";

describe("tailwind classes", () => {
  test("extendTailwind adds an app's @theme colours to every colour utility", () => {
    expect(tw("bg-brandx").background).toBeUndefined();
    extendTailwind({ colors: { brandx: "#ff0000", "brandx-soft": "#00ff00" } });
    expect(tw("bg-brandx text-brandx-soft border-brandx/50")).toMatchObject({ background: "#ff0000", foreground: "#00ff00", borderColor: "#ff000080" });
    // A colour that is not hex takes its opacity by mixing, as Tailwind v4 writes it.
    extendTailwind({ colors: { brandx: "oklch(51.975% 0.17686 142.495)" } });
    expect(tw("bg-brandx/50")).toEqual({ background: "color-mix(in oklab, oklch(51.975% 0.17686 142.495) 50%, transparent)" });    expect(() => extendTailwind({ colors: { "bad name": "#fff" } })).toThrow(TypeError);
  });
  test("layout, spacing and sizing", () => {
    expect(tw("flex flex-col items-center justify-between gap-2 p-4 px-6 mt-1 w-full h-10 min-w-0 max-w-md")).toEqual({
      display: "flex", direction: "column", align: "center", justify: "between", gap: 8,
      padding: { top: 16, right: 24, bottom: 16, left: 24 }, margin: { top: 4 },
      width: "100%", height: 40, minWidth: 0, maxWidth: 448,
    });
    expect(tw("w-1/2 -m-2 size-8 p-px p-[10px] w-[50%] absolute inset-0 -top-1 z-10")).toEqual({
      width: "50%", margin: -8, height: 32, padding: 10, position: "absolute",
      top: -4, right: 0, bottom: 0, left: 0, zIndex: 10,
    });
    // `grid` alone is one implicit column, as in CSS (Tarve's own grid default is two).
    expect(tw("grid gap-2")).toMatchObject({ display: "grid", columns: "none" });
    expect(tw("grid grid-cols-3 col-span-2 flex-1 grow shrink-0 hidden")).toEqual({
      display: "none", columns: 3, gridColumn: "span 2", flex: 1, grow: 1, shrink: 0,
    });
  });

  test("colours: palette, opacity modifier, theme tokens and arbitrary values", () => {
    expect(tw("bg-zinc-900 text-white border-red-500/50 bg-[#123456]")).toEqual({
      background: "#123456", foreground: "#ffffff", borderColor: "#fb2c3680",
    });
    expect(tw("bg-primary text-muted-foreground border-border")).toEqual({
      background: theme.colors.primary, foreground: theme.colors.mutedForeground, borderColor: theme.colors.border,
    });
    expect(tw("text-[#fff] bg-transparent")).toEqual({ foreground: "#fff", background: "transparent" });
  });

  test("typography", () => {
    expect(tw("text-sm font-semibold italic uppercase truncate leading-tight tracking-wide tabular-nums text-center")).toEqual({
      fontSize: 14, lineHeight: 1.25, fontWeight: 600, fontStyle: "italic", textTransform: "uppercase",
      overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", letterSpacing: 0.35,
      fontVariantNumeric: "tabular-nums", textAlign: "center",
    });
    expect(tw("text-[13px] font-mono font-[500] line-clamp-2 underline")).toEqual({
      fontSize: 13, fontFamily: "monospace", fontWeight: 500, lineClamp: 2, overflow: "hidden", textDecoration: "underline",
    });
    // CSS: text-left/right are physical (never flipped for right-to-left text); text-start/end are logical.
    expect([tw("text-left"), tw("text-right"), tw("text-start"), tw("text-end"), tw("text-justify")].map(s => s.textAlign))
      .toEqual(["left", "right", "start", "end", "justify"]);
  });

  test("borders, radius, shadow, opacity, cursor, transforms, transitions", () => {
    expect(tw("border border-t-2 rounded-lg shadow-md opacity-50 cursor-pointer select-none")).toEqual({
      borderWidth: { top: 2, right: 1, bottom: 1, left: 1 }, radius: 8,
      boxShadow: "0 4px 6px -1px #0000001a, 0 2px 4px -2px #0000001a",
      opacity: 0.5, cursor: "pointer", userSelect: "none",
    });
    expect(tw("border-2 border-dashed rounded-full ring-2 ring-blue-500 ring-offset-2")).toEqual({
      borderWidth: 2, borderStyle: "dashed", radius: 9999, outlineWidth: 2, outlineStyle: "solid",
      outlineColor: "#2b7fff", outlineOffset: 2,
    });
    expect(tw("scale-105 -translate-y-1 transition duration-300 ease-out aspect-video")).toEqual({
      transform: { scale: 1.05, y: -4 }, transition: { all: { duration: 300, easing: "easeOut" } }, aspectRatio: 16 / 9,
    });
  });

  test("state variants map to hover/focus/active/disabled; unsupported variants are dropped", () => {
    expect(tw("bg-white hover:bg-zinc-100 focus-visible:ring-2 active:scale-95 disabled:opacity-50 print:p-8 peer-checked:p-8 dark:bg-black")).toEqual({
      background: "#ffffff",
      dark: { background: "#000000" },
      hover: { background: "#f4f4f5" },
      focusVisible: { outlineWidth: 2, outlineStyle: "solid" },
      active: { transform: { scale: 0.95 } },
      disabled: { opacity: 0.5 },
    });
  });

  test("gradients compile to a linear gradient object, order-independent", () => {
    expect(tw("from-blue-500 bg-gradient-to-r to-purple-500")).toEqual({
      background: { type: "linear", to: "right", stops: [{ color: "#2b7fff", offset: 0 }, { color: "#ad46ff", offset: 1 }] },
    });
    // Tailwind 4's implicit end stop is transparent.
    expect(tw("bg-linear-to-br from-primary via-white hover:from-black")).toEqual({
      background: { type: "linear", to: "bottom right", stops: [{ color: theme.colors.primary, offset: 0 }, { color: "#ffffff", offset: 0.5 }, { color: "transparent", offset: 1 }] },
      hover: { background: { type: "linear", to: "bottom", stops: [{ color: "#000000", offset: 0 }, { color: "transparent", offset: 1 }] } },
    });
    expect(tw("bg-radial from-white to-black")).toEqual({ background: { type: "radial", stops: [{ color: "#ffffff", offset: 0 }, { color: "#000000", offset: 1 }] } });
    expect(tw("bg-conic-90 from-white via-20% via-black")).toEqual({ background: { type: "conic", from: 90, stops: [{ color: "#ffffff", offset: 0 }, { color: "#000000", offset: 0.2 }, { color: "transparent", offset: 1 }] } });
    expect(tw("mx-auto mt-2")).toEqual({ margin: { left: "auto", right: "auto", top: 8 } });
    expect(tw("shadow-md shadow-red-500/50 backdrop-blur-sm backdrop-saturate-150 animate-spin")).toEqual({
      boxShadow: "0 4px 6px -1px #fb2c3680, 0 2px 4px -2px #fb2c3680", glass: { blur: 8, saturate: 1.5 }, spin: 1000,
    });
    expect(tw("bg-gradient-to-r")).toEqual({});
  });

  test("gradient classes paint a Window's root as they paint a div, over the window's own colour", () => {
    // Native clears the window with the root's colour: under a gradient, the colour the Window has without one.
    const both = (className: string, selected = lightTheme, style?: Style) => {
      const { window, root } = compileTree(<Window theme={selected} className={className} style={style}><div /></Window>).document;
      const div = compileTree(<Window theme={selected}><div id="box" className={className} style={style} /></Window>).nodes.get("box")!.style.background;
      return { window: window.background, root: root.style.background, gradient: root.style.backgroundLayers?.at(-1), div };
    };
    const sides: Record<string, GradientSide> = { t: "top", tr: "top right", r: "right", br: "bottom right", b: "bottom", bl: "bottom left", l: "left", tl: "top left" };
    for (const [side, to] of Object.entries(sides)) {
      const { window, root, gradient, div } = both(`bg-gradient-to-${side} from-blue-500 via-green-500 to-red-500`);
      expect(gradient).toEqual({ type: "linear", to, stops: [{ color: "#2b7fff", offset: 0 }, { color: "#00c951", offset: 0.5 }, { color: "#fb2c36", offset: 1 }] });
      expect(div).toEqual(gradient);
      expect([window, root]).toEqual([lightTheme.colors.background, lightTheme.colors.background]);
    }
    expect(both("from-red-500").gradient).toEqual({ type: "linear", to: "bottom", stops: [{ color: "#fb2c36", offset: 0 }, { color: "#00000000", offset: 1 }] });
    for (const className of ["from-red-500", "via-red-500", "to-red-500", "bg-linear-45 from-red-500/50 to-blue-500/25", "bg-radial from-primary to-background/50", "bg-conic-90 from-primary via-20% via-black"]) {
      for (const selected of [lightTheme, darkTheme]) {
        const { window, root, gradient, div } = both(className, selected);
        expect(typeof gradient).toBe("object");
        expect(div).toEqual(gradient);
        expect([window, root]).toEqual([selected.colors.background, selected.colors.background]);
      }
    }
    // Theme tokens resolve against the Window's theme.
    expect(both("from-primary", lightTheme).gradient).not.toEqual(both("from-primary", darkTheme).gradient);
    const dark = "dark:bg-gradient-to-r dark:from-red-500 dark:to-blue-500";
    expect(both(dark, darkTheme)).toMatchObject({ root: darkTheme.colors.background, gradient: { type: "linear", to: "right", stops: [{ color: "#fb2c36", offset: 0 }, { color: "#2b7fff", offset: 1 }] } });
    expect(both(dark, darkTheme).div).toEqual(both(dark, darkTheme).gradient);
    expect(both(dark, lightTheme)).toEqual({ window: lightTheme.colors.background, root: lightTheme.colors.background, gradient: undefined, div: undefined });
    // An explicit `style.background` wins over the classes, dark: ones too, as inline CSS does; a gradient one over a colour class.
    for (const className of ["bg-gradient-to-r from-red-500 to-blue-500", "dark:from-red-500"]) {
      expect(both(className, darkTheme, { background: "#123456" })).toEqual({ window: "#123456", root: "#123456", gradient: undefined, div: "#123456" });
    }
    const styled = both("bg-red-500", lightTheme, { background: { type: "linear", to: "left", stops: ["#ff0000", "#0000ff"] } });
    expect(typeof styled.gradient).toBe("object");
    expect(styled.div).toEqual(styled.gradient);
    expect([styled.window, styled.root]).toEqual([lightTheme.colors.background, lightTheme.colors.background]);
    // A colour class still colours the window.
    expect(both("bg-red-500")).toEqual({ window: "#fb2c36", root: "#fb2c36", gradient: undefined, div: "#fb2c36" });
  });

  test("a gradient on a see-through Window, or one written as CSS, paints over the colour the Window has without one", () => {
    const paint = (props: Record<string, unknown>) => {
      const { window, root } = compileTree(<Window theme={lightTheme} {...props}><div /></Window>).document;
      return { window: window.background, root: root.style.background, layers: root.style.backgroundLayers };
    };
    for (const backdrop of ["transparent", "mica", "blur", { material: "acrylic" }]) {
      const own = paint({ backdrop });
      expect(own).toEqual({ window: "#fafafa00", root: "#fafafa00", layers: undefined });
      expect(paint({ backdrop, className: "bg-gradient-to-b from-black/60 to-transparent" }))
        .toEqual({ ...own, layers: [{ type: "linear", to: "bottom", stops: [{ color: "#00000099", offset: 0 }, { color: "#00000000", offset: 1 }] }] });
    }
    const css: Style["backgroundLayers"] = [{ type: "linear", to: "right", stops: [{ color: "#ff0000" }, { color: "#0000ff" }] }];
    expect(paint({ className: "bg-[linear-gradient(to_right,red,blue)]" })).toEqual({ window: "#fafafa", root: "#fafafa", layers: css });
    expect(paint({ style: { background: "linear-gradient(to right, red, blue)" } })).toEqual({ window: "#fafafa", root: "#fafafa", layers: css });
    expect(paint({ backdrop: "blur", style: { background: "linear-gradient(to right, red, blue)" } })).toEqual({ window: "#fafafa00", root: "#fafafa00", layers: css });
    // CSS layers over a colour: that colour is the window's.
    expect(paint({ style: { background: "linear-gradient(to right, red, blue), #00ff00" } })).toEqual({ window: "#00ff00", root: "#00ff00", layers: css });
  });

  test("a state's background takes the place of a Window's gradient, as on a div", () => {
    const G = "bg-gradient-to-b from-blue-500 to-blue-500";
    const blue: NonNullable<Style["backgroundLayers"]>[number] = { type: "linear", to: "bottom", stops: [{ color: "#2b7fff", offset: 0 }, { color: "#2b7fff", offset: 1 }] };
    const root = (className: string, style?: Style) => compileTree(<Window theme={lightTheme} className={className} style={style}><div /></Window>).document.root.style;
    // A gradient state paints over the window's own colour, as the base does.
    expect(root(`${G} hover:from-red-500`).hover)
      .toEqual({ background: "#fafafa", backgroundLayers: [{ type: "linear", to: "bottom", stops: [{ color: "#fb2c36", offset: 0 }, { color: "#00000000", offset: 1 }] }] });
    // A colour state hides the gradient with an empty list, and keeps the layers above it.
    expect(root(`${G} hover:bg-red-500`).hover).toEqual({ background: "#fb2c36", backgroundLayers: [] });
    expect(root(`${G} inactive:bg-red-500`).inactive).toEqual({ background: "#fb2c36", backgroundLayers: [] });
    expect(root(G, { backgroundLayers: ["#00ff0080"], hover: { background: "#ff0000" } }).hover).toEqual({ background: "#ff0000", backgroundLayers: ["#00ff0080"] });
    // Layers alone lie over the gradient.
    expect(root(G, { active: { backgroundLayers: ["#ff000080"] } }).active).toEqual({ backgroundLayers: ["#ff000080", blue] });
    // The class's cached state style is not the Window's.
    expect(compileTree(<Window theme={lightTheme}><div id="box" className={`${G} hover:bg-red-500`} /></Window>).nodes.get("box")!.style.hover).toEqual({ background: "#fb2c36" });
    // A Window of one colour keeps its states as written.
    expect(root("bg-red-500 hover:bg-blue-500").hover).toEqual({ background: "#2b7fff" });
  });

  test("a variant's filter functions add to the element's, as Tailwind's filter variables do", () => {
    expect(tw("blur-sm hover:grayscale")).toEqual({ filter: { blur: 8 }, hover: { filter: [{ blur: 8 }, { grayscale: 1 }] } });
    expect(tw("hover:grayscale blur-sm")).toEqual({ filter: { blur: 8 }, hover: { filter: [{ blur: 8 }, { grayscale: 1 }] } });
    expect(tw("grayscale sepia hover:grayscale-0 focus:blur-none")).toEqual({
      filter: [{ grayscale: 1 }, { sepia: 1 }], hover: { filter: [{ grayscale: 0 }, { sepia: 1 }] }, focus: { filter: [{ grayscale: 1 }, { sepia: 1 }] },
    });
    expect(tw("backdrop-blur-md hover:backdrop-grayscale")).toEqual({ glass: { blur: 12 }, hover: { glass: { blur: 12, filter: [{ grayscale: 1 }] } } });
    expect(tw("backdrop-saturate-150 hover:backdrop-blur-sm")).toEqual({ glass: { blur: 0, saturate: 1.5 }, hover: { glass: { blur: 8, saturate: 1.5 } } });
    expect(tw("blur-sm md:grayscale md:hover:invert")).toEqual({
      filter: { blur: 8 }, md: { filter: [{ blur: 8 }, { grayscale: 1 }], hover: { filter: [{ blur: 8 }, { grayscale: 1 }, { invert: 1 }] } },
    });
  });

  test("a state that leaves no filter function says so, and keeps none of the element's", () => {
    expect(tw("blur-sm hover:blur-none")).toEqual({ filter: { blur: 8 }, hover: { filter: [] } });
    expect(tw("blur-sm grayscale hover:filter-none")).toEqual({ filter: [{ blur: 8 }, { grayscale: 1 }], hover: { filter: [] } });
    const native = (className: string, width = 600, selected = lightTheme) => compileTree(
      <Window theme={selected} width={width}><div id="box" className={className} /></Window>,
    ).nodes.get("box")!.style as Record<string, unknown>;
    expect(native("blur-sm hover:blur-none")).toMatchObject({ filter: { blur: 8 }, hover: { filter: [] } });
    expect(native("blur-sm grayscale hover:filter-none")).toMatchObject({ hover: { filter: [] } });
    // The functions a sibling wrapper adds are cleared too, while both wrappers apply.
    expect(native("md:blur-sm dark:hover:blur-none", 1024, darkTheme)).toMatchObject({ filter: { blur: 8 }, hover: { filter: [] } });
    expect(native("blur-none").filter).toBeUndefined();
    // A glass without `blur` is none: the native tree draws no glass while hovered.
    const glass = tw("backdrop-blur-md hover:backdrop-filter-none") as Record<string, unknown>;
    expect(glass.glass).toEqual({ blur: 12 });
    expect(glass.hover).toEqual({ glass: {} });
  });

  test("an element's state composes with the functions md: and dark: add, as both apply at once", () => {
    const wide = tw("md:grayscale hover:invert");
    expect(wide.hover).toEqual({ filter: [{ invert: 1 }] });
    expect((wide.md as Record<string, unknown>).hover).toEqual({ filter: [{ grayscale: 1 }, { invert: 1 }] });
    const dark = tw("grayscale hover:blur-sm dark:sepia");
    expect((dark.dark as Record<string, unknown>).hover).toEqual({ filter: [{ blur: 8 }, { grayscale: 1 }, { sepia: 1 }] });
    expect(tw("hover:invert md:sepia md:hover:grayscale").md).toEqual({
      filter: [{ sepia: 1 }], hover: { filter: [{ grayscale: 1 }, { invert: 1 }, { sepia: 1 }] },
    });
  });

  test("gap-x/gap-y, justify-around/evenly and dark: variants", () => {
    expect(tw("gap-x-4 gap-y-2 justify-around")).toEqual({ columnGap: 16, rowGap: 8, justify: "around" });
    expect(tw("justify-evenly")).toEqual({ justify: "evenly" });
    expect(tw("bg-white text-black dark:bg-zinc-900 dark:text-white dark:hover:bg-zinc-800 dark:from-black dark:to-white")).toEqual({
      background: "#ffffff", foreground: "#000000",
      dark: {
        background: { type: "linear", to: "bottom", stops: [{ color: "#000000", offset: 0 }, { color: "#ffffff", offset: 1 }] },
        foreground: "#ffffff", hover: { background: "#27272a" },
      },
    });
  });

  test("dark: overrides apply under a dark window theme only and never reach the native tree", () => {
    const scene = (selected: typeof lightTheme) => compileTree(
      <Window theme={selected}>
        <div id="box" className="bg-white hover:bg-zinc-100 dark:bg-zinc-900 dark:hover:bg-zinc-800" style={{ justifyContent: "space-evenly" }} />
      </Window>,
    );
    const light = scene(lightTheme).nodes.get("box")!.style as Record<string, unknown>;
    expect(light).toMatchObject({ background: "#ffffff", hover: { background: "#f4f4f5" }, justify: "evenly" });
    expect("dark" in light).toBe(false);
    const dark = scene(darkTheme).nodes.get("box")!.style as Record<string, unknown>;
    expect(dark).toMatchObject({ background: "#18181b", hover: { background: "#27272a" } });
    expect("dark" in dark).toBe(false);
  });

  test("per-side and per-corner radii, collapsing back to a number when uniform", () => {
    expect(tw("rounded-t-lg")).toEqual({ radius: { topLeft: 8, topRight: 8, bottomRight: 0, bottomLeft: 0 } });
    expect(tw("rounded-lg rounded-b-none")).toEqual({ radius: { topLeft: 8, topRight: 8, bottomRight: 0, bottomLeft: 0 } });
    expect(tw("rounded-tl-xl rounded-br-[3px]")).toEqual({ radius: { topLeft: 12, topRight: 0, bottomRight: 3, bottomLeft: 0 } });
    expect(tw("rounded-t-md rounded-b-md")).toEqual({ radius: 6 });
    expect(tw("rounded-l rounded-r")).toEqual({ radius: 4 });
    expect(tw("rounded-t-lg rounded-full")).toEqual({ radius: 9999 });
    const tree = compileTree(
      <Window theme={lightTheme}>
        <div id="tab" className="rounded-t-lg bg-white" />
        <div id="alias" style={{ borderRadius: { topLeft: 2 } }} />
      </Window>,
    );
    expect(tree.nodes.get("tab")!.style.radius).toEqual({ topLeft: 8, topRight: 8, bottomRight: 0, bottomLeft: 0 });
    expect(tree.nodes.get("alias")!.style.radius).toEqual({ topLeft: 2 });
  });

  test("theme tokens take an opacity modifier, resolved against the active theme", () => {
    expect(tw("bg-primary/50 border-border/0")).toEqual({ background: `${theme.colors.primary}/50`, borderColor: `${theme.colors.border}/0` });
    const scene = (selected: typeof lightTheme) => compileTree(
      <Window theme={selected}><div id="box" class="bg-primary/50 hover:bg-primary/100" /></Window>,
    ).nodes.get("box")!.style;
    expect(scene(lightTheme).background).toBe(`${lightTheme.colors.primary}80`);
    expect(scene(lightTheme).hover?.background).toBe(`${lightTheme.colors.primary}ff`);
    expect(scene(darkTheme).background).toBe(`${darkTheme.colors.primary}80`);
  });

  test("dark: reaches inline spans inside text", () => {
    const run = (selected: typeof lightTheme) => {
      const tree = compileTree(
        <Window theme={selected}><p id="p"><span class="text-zinc-900 dark:text-white">hi</span></p></Window>,
      );
      const node = tree.nodes.get("p") as unknown as { runs?: { style?: { foreground?: string } }[] };
      return JSON.stringify(node);
    };
    expect(run(lightTheme)).toContain("#18181b");
    expect(run(lightTheme)).not.toContain("#ffffff");
    expect(run(darkTheme)).toContain("#ffffff");
  });

  test("font size with line height and arbitrary colours with opacity", () => {
    expect(tw("text-sm/6")).toEqual({ fontSize: 14, lineHeight: "24px" });
    // A length is a length whatever font size the text ends up with.
    expect(tw("leading-6")).toEqual({ lineHeight: "24px" });
    expect(tw("text-base/tight")).toEqual({ fontSize: 16, lineHeight: 1.25 });
    expect(tw("text-[#fff]/50 bg-[#102030]/25")).toEqual({ foreground: "#ffffff80", background: "#10203040" });
  });

  test("contiguous text children of a box are one anonymous text node, as in CSS", () => {
    const count = 0;
    const tree = compileTree(
      <Window theme={lightTheme}>
        <div id="label" class="flex">Mark {count} as read</div>
        <div id="mixed">Hello <span class="font-bold">world</span> again {2}!</div>
      </Window>,
    );
    const texts = (id: string) => [...tree.nodes.values()].filter(node => node.id.startsWith(`${id}/`) && node.kind === "text").map(node => node.text);
    expect(texts("label")).toEqual(["Mark 0 as read"]);
    expect(texts("mixed")).toEqual(["Hello", "world", "again 2!"]);
  });

  test("alignment, transforms, group-hover, focus-within and pointer-events", () => {
    expect(tw("items-baseline self-end content-between justify-items-center justify-self-start place-self-center justify-stretch text-justify")).toEqual({
      align: "baseline", alignSelf: "center", alignContent: "between", justifyItems: "center", justifySelf: "center", justify: "stretch", textAlign: "justify",
    });
    expect(tw("rotate-45 -rotate-12 skew-x-6 origin-top-left scale-110")).toEqual({ transform: { rotate: -12, skewX: 6, originX: 0, originY: 0, scale: 1.1 } });
    expect(tw("group pointer-events-none group-hover:bg-red-500 focus-within:ring-2")).toEqual({
      group: true, pointerEvents: "none", groupHover: { background: "#fb2c36" }, focusWithin: { outlineWidth: 2, outlineStyle: "solid" },
    });
    expect(tw("group-active:scale-90 group-active:opacity-50")).toEqual({ groupActive: { transform: { scale: 0.9 }, opacity: 0.5 } });
  });

  test("positional and responsive variants nest as wrapper styles the reconciler folds", () => {
    expect(tw("first:mt-0 last:mb-0 odd:bg-muted even:bg-card md:p-6 lg:hover:bg-white dark:md:bg-black")).toEqual({
      first: { margin: { top: 0 } }, last: { margin: { bottom: 0 } }, odd: { background: theme.colors.muted }, even: { background: theme.colors.card },
      md: { padding: 24 }, lg: { hover: { background: "#ffffff" } }, dark: { md: { background: "#000000" } },
    });
    const rows = (width: number) => compileTree(
      <Window theme={lightTheme} width={width}>
        <div id="list">
          {["a", "b", "c"].map(item => <div key={item} id={item} class="p-2 first:pt-0 last:pb-0 odd:bg-muted md:p-4 lg:p-6" />)}
        </div>
      </Window>,
    );
    const narrow = rows(600);
    const style = (tree: ReturnType<typeof compileTree>, id: string) => tree.nodes.get(id)!.style as Record<string, unknown>;
    expect(style(narrow, "a")).toMatchObject({ padding: { top: 0, right: 8, bottom: 8, left: 8 }, background: lightTheme.colors.muted });
    expect(style(narrow, "b").padding).toBe(8);
    expect(style(narrow, "b").background).toBeUndefined();
    expect(style(narrow, "c")).toMatchObject({ padding: { top: 8, right: 8, bottom: 0, left: 8 }, background: lightTheme.colors.muted });
    expect(narrow.usesViewport).toBe(true);
    expect(narrow.document.root.reportSize).toBe(true);
    expect(style(rows(800), "b").padding).toBe(16);
    expect(style(rows(1100), "b").padding).toBe(24);
    for (const key of ["first", "last", "odd", "even", "md", "lg"]) expect(key in style(narrow, "b")).toBe(false);
  });

  test("composes like clsx and later classes win", () => {
    expect(tw("p-2", false, null, undefined, "p-4")).toEqual({ padding: 16 });
    expect(tw("")).toEqual({});
    expect(tw("unknown-class nonsense")).toEqual({});
  });

  test("className on intrinsics compiles into style at the JSX call site; inline style wins", () => {
    const node = jsx("div", { className: "p-4 bg-red-500 hover:bg-red-600", style: { background: "blue", hover: { opacity: 0.5 } } });
    expect(node.props.className).toBeUndefined();
    expect(node.props.style).toEqual({ padding: 16, background: "blue", hover: { opacity: 0.5 } });
    // As in CSS, over the class's responsive and state variants too; the style's own states win over it.
    const variants = jsx("div", { className: "p-4 md:p-8 md:hover:p-2 md:hover:opacity-50 hover:text-white dark:bg-black", style: { padding: 4, color: "red", hover: { color: "blue" } } });
    expect(variants.props.style).toEqual({ padding: 4, color: "red", md: { hover: { opacity: 0.5 } }, dark: { background: "#000000" }, hover: { color: "blue" } });
    const aliased = jsx("div", { className: "bg-red-500 flex-col", style: { backgroundColor: "blue" } });
    expect(aliased.props.style).toEqual({ direction: "column", backgroundColor: "blue" });
    const plain = jsx("div", { class: "p-2 bg-white", className: "p-4" });
    expect(plain.props.class).toBeUndefined();
    expect(plain.props.style).toEqual({ padding: 16, background: "#ffffff" });
    expect((<span class="text-sm" />).props.style).toEqual({ fontSize: 14, lineHeight: 1.429 });
  });

  test("className reaches the native tree through div, span and components", () => {
    const tree = compileTree(
      <Window theme={lightTheme}>
        <div id="box" className="flex items-center gap-2 p-3 bg-zinc-100 rounded-md hover:bg-zinc-200">
          <span id="label" className="text-sm font-medium text-zinc-900">hi</span>
          <View id="panel" className="flex-1 bg-primary" />
        </div>
      </Window>,
    );
    const find = (id: string, node: any): any => node.id === id ? node : (node.children ?? []).map((c: any) => find(id, c)).find(Boolean);
    const box = find("box", tree.document.root);
    expect(box.style).toMatchObject({ direction: "row", align: "center", gap: 8, padding: 12, background: "#f4f4f5", radius: 6 });
    expect(box.style.hover).toMatchObject({ background: "#e4e4e7" });
    expect(find("label", tree.document.root).style).toMatchObject({ fontSize: 14, fontWeight: 500, foreground: "#18181b" });
    expect(find("panel", tree.document.root).style).toMatchObject({ flex: 1, background: lightTheme.colors.primary });
  });
});
