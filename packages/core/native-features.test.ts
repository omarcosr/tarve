import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { CORE_IMAGE_EXPORTS, CORE_SVG_EXPORTS, detectNativeFeatures, IMAGE_ELEMENTS, LINK_ORDER_KEYS, linkOrderSummary, NATIVE_VARIANTS, nativeFeaturesFor, orderNativeLink, parseNativeFeatures, pickNativeVariant, SVG_ELEMENTS, variantFeatures } from "./native-features";
import { userLinkerConfigured } from "./rust-app";

test("a plain app needs no optional native feature on Windows", () => {
  const source = `import { Button, Text, Window, createApp } from "@tarve/core";\njsx(Window, { children: jsx(Text, {}) });`;
  expect(nativeFeaturesFor(source, "win32").features).toEqual([]);
  expect(nativeFeaturesFor(source, "linux").features).toEqual(["vello-gpu"]);
  expect(nativeFeaturesFor(`${source}\ncreateApp(View, { renderer: "cpu" });`, "linux").features).toEqual([]);
});

test("components, intrinsics and URLs pull their features", () => {
  expect(nativeFeaturesFor(`import { Markdown } from "@tarve/core";`, "win32").features).toEqual(["syntax", "markdown"]);
  expect(nativeFeaturesFor(`import { Code as Source } from "@tarve/core";`, "win32").features).toEqual(["syntax"]);
  expect(nativeFeaturesFor(`jsx("video", { src: "clip.mp4" })`, "win32").features).toEqual(["media", "svg"]);
  expect(nativeFeaturesFor(`jsx("img", { src: "https://example.com/a.png" })`, "win32").features).toEqual(["net", "images", "svg"]);
  expect(nativeFeaturesFor(`jsx("svg", { xmlns: "http://www.w3.org/2000/svg" })`, "win32").features).toEqual(["svg"]);
  expect(nativeFeaturesFor(`import { Image } from "@tarve/core";\nconst cover = "https://example.com/c.jpg";`, "win32").features).toEqual(["net", "images", "svg"]);
});

/** The features `source`, which may draw a View, pulls on Windows, of images and svg. */
function drawn(source: string): string[] {
  return nativeFeaturesFor(`import { View } from "@tarve/core";\n${source}`, "win32").features.filter(feature => feature === "images" || feature === "svg");
}

test("images and svg: what draws an image takes both (an image may be an SVG file), an SVG or icon takes svg", () => {
  for (const name of ["Image", "Avatar", "Message", "OffscreenCanvas", "createImageBitmap", "loadImageSource"]) {
    expect(drawn(`import { Button, ${name} as Shown } from "@tarve/core";`)).toEqual(["images", "svg"]);
  }
  for (const name of ["Icon", "Svg", "TitleBar", "Select", "Checkbox", "Spinner", "Toaster", "toast"]) {
    expect(drawn(`import { Button, ${name} } from "@tarve/core";`)).toEqual(["svg"]);
  }
  expect(drawn(`import * as tarve from "@tarve/core";\njsx(tarve.Window, { children: jsx(tarve.Image, { src: "a.png" }) });`)).toEqual(["images", "svg"]);
  expect(drawn(`import * as tarve from "@tarve/core";\njsx(tarve.Window, { children: jsx(tarve.Text, {}) });`)).toEqual([]);
  // Elements: their own, and those core draws with an icon.
  expect(drawn(`jsx("img", { src: "a.png" })`)).toEqual(["images", "svg"]);
  expect(drawn(`jsxs("image", {})`)).toEqual(["images", "svg"]);
  for (const tag of ["svg", "select", "details", "input", "audio", "video"]) expect(drawn(`jsx("${tag}", {})`)).toEqual(["svg"]);
  // Markup in strings (Svelte's templates, HTML a DOM parses).
  expect(drawn(`var root = $.from_html(\`<div><img src="a.png"></div>\`);`)).toEqual(["images", "svg"]);
  expect(drawn(`el.innerHTML = '<p><svg viewBox="0 0 1 1"></svg></p>';`)).toEqual(["svg"]);
  // A drawn menu bar and toasts carry icons.
  expect(drawn(`app.menuBar([{ label: "File", items: [] }]);`)).toEqual(["svg"]);
});

test("CSS images, image files and data URLs pull images", () => {
  expect(drawn(`jsx(View, { style: { background: "url(hero.png) center / cover" } })`)).toEqual(["images", "svg"]);
  expect(drawn(`jsx(View, { style: { backgroundImage: "url('a.png')" } })`)).toEqual(["images", "svg"]);
  expect(drawn(`jsx(View, { className: "bg-[url(/hero.webp)] p-4" })`)).toEqual(["images", "svg"]);
  expect(drawn(`const tray = app.tray({ icon: "tray.jpg" });`)).toEqual(["images", "svg"]);
  expect(drawn(`const logo = "data:image/png;base64,iVBORw0KGgo=";`)).toEqual(["images", "svg"]);
  expect(drawn(`const logo = "assets/logo.svg";`)).toEqual(["svg"]);
  // `new URL(...)` is no CSS image.
  expect(drawn(`const base = new URL("./x", import.meta.url);`)).toEqual([]);
});

test("PNG and ICO icons, notification pictures, Markdown and 3D textures need neither", () => {
  // Window, tray and taskbar icons decode PNG and ICO without the image decoders.
  expect(drawn(`createApp(App, { icon: "icon.png" });\napp.tray({ icon: "tray.ico", tooltip: "T" });\napp.jumpList({ tasks: [{ title: "New", icon: "C:/app/new.ico" }] });`)).toEqual([]);
  // A notification's picture and media artwork are a path or URL the system shows.
  expect(drawn(`app.notify({ title: "Done", image: "C:/Users/a/pic.png" });`)).toEqual([]);
  // Markdown shows an image as its alt text (native/src/rich.rs).
  expect(drawn(`import { Markdown } from "@tarve/core";\njsx(Markdown, { source: "![logo](logo.png)" });`)).toEqual([]);
  // A scene's textures decode in the 3D renderer.
  expect(drawn(`jsx("scene", { children: jsx("mesh", { material: { texture: "C:/wood.png" } }) })`)).toEqual([]);
});

test("canvas images, the clipboard's, pastes, drops and drags between apps pull images", () => {
  for (const call of ["ctx.drawImage(photo, 0, 0)", "ctx.createPattern(tile, \"repeat\")", "canvas.toDataURL(\"image/webp\")", "canvas.toBlob(save)",
    "bitmap.convertToBlob()", "new OffscreenCanvas(4, 4)", "await createImageBitmap(blob)", "await app.clipboard.readImage()",
    "await app.clipboard.writeImage(bytes)", "jsx(View, { onPaste: paste })", "jsx(View, { onDataDrop: drop })", "app.startDrag(\"a\", { image: png })"]) {
    expect(drawn(call)).toEqual(["images", "svg"]);
  }
  // Within the app, files and text dragged need no decoder.
  expect(drawn(`jsx(View, { onDrop: drop, onFileDrop: files, onDragStart: start })`)).toEqual([]);
});

test("in doubt both stay in: element types from data, code loaded at run time", () => {
  const both = ["images", "svg"];
  // Element types the bundle does not show to be a component or a tag.
  expect(drawn(`const Tag = node.tag;\njsx(Tag, { children: node.text });`)).toEqual(both);
  expect(drawn(`function Box(props) { return jsx(props.as, props); }`)).toEqual(both);
  expect(drawn(`function wrap(Inner) { return jsx(Inner, {}); }`)).toEqual(both);
  expect(drawn("jsx(`h${level}`, {})")).toEqual(both);
  expect(drawn(`import * as tarve from "@tarve/core";\nconst Shown = tarve[name];`)).toEqual(both);
  // Components the bundle declares are no doubt.
  expect(drawn(`import { Fragment, jsx } from "@tarve/core/jsx-runtime";\nimport { Text as Text2, component as component2 } from "@tarve/core";\nfunction Row2(props) { return jsx(Text2, props); }\nvar Card = component2(() => jsx(Row2, {}));\nconst Item = ({ label }) => jsx(Card, {});\nclass Panel {}\njsx(Item, {});\njsx(Panel, {});\njsx(Fragment, {});`)).toEqual([]);
  // Code the bundle does not hold.
  for (const code of ["await import(pluginPath)", "require(name)", "await loadPlugins()", "new Worker(url)", "eval(code)", "new Function(\"return 1\")", "await import(\"@tarve/core\")"]) {
    expect(drawn(code)).toEqual(both);
  }
  expect(drawn(`await import("node:fs");`)).toEqual([]);
});

test("a 3D scene pulls scene3d, which only the full library carries", () => {
  expect(nativeFeaturesFor(`import { Scene, Mesh } from "@tarve/core";`, "win32").features).toEqual(["scene3d"]);
  expect(nativeFeaturesFor(`jsx("scene", { children: jsx("mesh", { geometry: { type: "box" } }) })`, "win32").features).toEqual(["scene3d"]);
  // "light" and "group" are also a theme and a control role: they alone are no scene.
  expect(nativeFeaturesFor(`import { View } from "@tarve/core";\njsx(View, { appearance: "light", control: { role: "group" } })`, "win32").features).toEqual([]);
  expect(pickNativeVariant(["scene3d"], "win32")).toBeUndefined();
});

test("URLs the app only fetches or lists need no native net (#19)", () => {
  const source = `import { Button, Text } from "@tarve/core";\nconst mirrors = ["https://example.com/redis.zip"];\nawait fetch(mirrors[0]);`;
  expect(nativeFeaturesFor(source, "win32").features).toEqual([]);
});

test("explicit feature lists are validated and keep images and svg, which only auto leaves out", () => {
  expect(parseNativeFeatures(undefined)).toBe("auto");
  expect(parseNativeFeatures("all")).toBe("all");
  expect(parseNativeFeatures("net, media")).toEqual(["net", "media", "images", "svg"]);
  expect(parseNativeFeatures(["markdown"])).toEqual(["markdown", "images", "svg"]);
  expect(parseNativeFeatures("svg,images")).toEqual(["images", "svg"]);
  expect(parseNativeFeatures("core")).toEqual(["images", "svg"]);
  expect(parseNativeFeatures("none")).toEqual(["images", "svg"]);
  expect(() => parseNativeFeatures("gpu")).toThrow(/Unknown native feature/);
  expect(() => parseNativeFeatures("image")).toThrow("Expected all, auto, core or a list of vello-gpu, syntax, markdown, net, media, scene3d, images, svg.");
});

test("examples resolve to the features they use", async () => {
  const examples = join(import.meta.dir, "../../examples");
  // The counter's TitleBar draws its buttons' icons as SVG; it shows no image.
  const counter = await detectNativeFeatures(join(examples, "counter/counter.tsx"), "win32");
  expect(counter).toEqual({ features: ["svg"], reasons: { svg: "TitleBar" } });
  expect((await detectNativeFeatures(join(examples, "basic/basic.tsx"), "win32")).features).toEqual(expect.arrayContaining(["images", "svg"]));
  expect((await detectNativeFeatures(join(examples, "rich-content/rich-content.tsx"), "win32")).features).toContain("markdown");
  expect((await detectNativeFeatures(join(examples, "video/video.tsx"), "win32")).features).toContain("media");
  // Svelte's DOM makes elements from markup at run time.
  expect((await detectNativeFeatures(join(examples, "svelte/main.ts"), "win32")).features).toEqual(expect.arrayContaining(["images", "svg"]));
});

test("style sheets and files imported as text are scanned", async () => {
  const folder = mkdtempSync(join(tmpdir(), "tarve-native-css-"));
  try {
    mkdirSync(join(folder, "styles"));
    writeFileSync(join(folder, "styles", "app.css"), ".hero { background-image: url(hero.png); }");
    writeFileSync(join(folder, "theme.txt"), ".card { background: url('card.png') }");
    writeFileSync(join(folder, "plain.css"), ".card { color: red }");
    const app = (name: string, imports: string) => {
      writeFileSync(join(folder, name), `${imports}\nimport { Text } from "@tarve/core";\nexport const view = Text;`);
      return join(folder, name);
    };
    expect((await detectNativeFeatures(app("css.ts", `import "./styles/app.css";`), "win32")).features).toEqual(["images", "svg"]);
    expect((await detectNativeFeatures(app("text.ts", `import sheet from "./theme.txt" with { type: "text" };\nconsole.log(sheet);`), "win32")).features).toEqual(["images", "svg"]);
    expect((await detectNativeFeatures(app("plain.ts", `import "./plain.css";`), "win32")).features).toEqual([]);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("a library's own ways of loading @tarve/core keep what it may draw, as esbuild bundles them", async () => {
  const folder = mkdtempSync(join(tmpdir(), "tarve-native-cjs-"));
  try {
    const app = async (name: string, library: string, use: string) => {
      writeFileSync(join(folder, `${name}-library.${name === "cjs" ? "cjs" : "mjs"}`), library);
      writeFileSync(join(folder, `${name}.ts`), `import { Text } from "@tarve/core";\nimport { renderCard } from "./${name}-library.${name === "cjs" ? "cjs" : "mjs"}";\n${use}\nexport const view = Text;`);
      return (await detectNativeFeatures(join(folder, `${name}.ts`), "win32")).features;
    };
    const use = "export const card = renderCard();";
    // What tsc writes with `module: commonjs`.
    expect(await app("cjs", `"use strict";\nObject.defineProperty(exports, "__esModule", { value: true });\nconst core_1 = require("@tarve/core");\nexports.renderCard = () => (0, core_1.Avatar)({ src: globalThis.photo });`, use)).toEqual(["images", "svg"]);
    expect(await app("default", `import core from "@tarve/core";\nexport const renderCard = () => core.Avatar({ src: globalThis.photo });`, use)).toEqual(["images", "svg"]);
    expect(await app("create", `import { createRequire } from "node:module";\nconst load = createRequire(import.meta.url);\nexport const renderCard = () => load("@tarve/core").Icon({});`, use)).toEqual(["images", "svg"]);
    // An ordinary import is no doubt.
    expect(await app("plain", `import { Button } from "@tarve/core";\nexport const renderCard = () => Button({});`, use)).toEqual([]);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("a capture keeps the image encoders unless its path is a literal .png", () => {
  expect(drawn(`await app.capture("shot.png");`)).toEqual([]);
  expect(drawn("await app.capture(`${folder}/shot.png`);")).toEqual([]);
  expect(drawn(`await app.capture(path);`)).toEqual(["images", "svg"]);
  expect(drawn(`await app.capture("shots/" + name);`)).toEqual(["images", "svg"]);
});

test("the smallest prebuilt variant covering the app is picked; every variant carries images and svg", () => {
  expect(pickNativeVariant([], "win32")?.name).toBe("core");
  expect(pickNativeVariant(["images", "svg"], "win32")?.name).toBe("core");
  expect(pickNativeVariant(["markdown"], "win32")?.name).toBe("rich");
  expect(pickNativeVariant(["net", "images"], "win32")?.name).toBe("media");
  expect(pickNativeVariant(["syntax", "media", "svg"], "win32")?.name).toBe("rich-media");
  expect(pickNativeVariant(["vello-gpu"], "win32")).toBeUndefined();
  expect(pickNativeVariant(["vello-gpu", "images", "svg"], "linux")?.name).toBe("core");
  expect(variantFeatures({ name: "rich", features: ["syntax", "markdown"] }, "linux")).toEqual(["vello-gpu", "syntax", "markdown", "images", "svg"]);
  for (const variant of NATIVE_VARIANTS) {
    for (const platform of ["win32", "linux"]) expect(variantFeatures(variant, platform)).toEqual(expect.arrayContaining(["images", "svg"]));
  }
});

/**
 * packages/core/src's top-level declarations that draw an image or an SVG (`seed`), themselves or
 * through those they call (by name, resolved through imports): each `file#name` with the one it calls
 * that draws. Those `stops` names draw only when the app asks for it in a way the detector sees by
 * itself: what calls them does not draw for it. `callees` gives what a declaration calls.
 */
function coreDrawers(seed: RegExp, stops: (key: string) => boolean): { reached: Map<string, string>; exported: Map<string, string>; callees: Map<string, string[]> } {
  const root = join(import.meta.dir, "src");
  const files = new Map<string, string>();
  const walk = (directory: string) => {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) walk(path);
      else if (/\.ts$/.test(entry.name) && !/\.(?:test|d)\.ts$/.test(entry.name)) {
        // Comments name components they do not call.
        files.set(relative(root, path).replaceAll("\\", "/"), readFileSync(path, "utf8").replace(/^\s*(?:\/\/|\/?\*).*$/gm, ""));
      }
    }
  };
  walk(root);
  const target = (from: string, specifier: string) => {
    const base = relative(root, resolve(root, dirname(from), specifier)).replaceAll("\\", "/");
    return [`${base}.ts`, `${base}/index.ts`].find(path => files.has(path));
  };
  const imports = new Map<string, Map<string, string>>();
  const reexports = new Map<string, Map<string, string>>();
  const declarations = new Map<string, string>();
  for (const [file, text] of files) {
    const imported = new Map<string, string>(), reexported = new Map<string, string>();
    for (const match of text.matchAll(/(import|export)\s+(?:type\s+)?\{([^}]*)\}\s*from\s*"(\.[^"]+)"/g)) {
      const from = target(file, match[3]!);
      if (!from) continue;
      for (const part of match[2]!.split(",")) {
        const [name, local] = part.replace(/^\s*type\s+/, "").trim().split(/\s+as\s+/).map(word => word.trim());
        if (name) (match[1] === "import" ? imported : reexported).set(local || name, `${from}#${name}`);
      }
    }
    imports.set(file, imported);
    reexports.set(file, reexported);
    let name: string | undefined, body: string[] = [];
    const flush = () => { if (name) declarations.set(`${file}#${name}`, (declarations.get(`${file}#${name}`) ?? "") + body.join("\n")); };
    for (const line of text.split("\n")) {
      const declared = /^(?:export\s+)?(?:default\s+)?(?:async\s+)?(?:function\*?|const|let|var|class)\s+([\w$]+)/.exec(line);
      if (declared) { flush(); name = declared[1]; body = [line.slice(declared[0].length)]; }
      else if (/^[^\s}\])]/.test(line)) { flush(); name = undefined; body = []; }
      else body.push(line);
    }
    flush();
  }
  const origin = (key: string): string => {
    const [file, name] = key.split("#") as [string, string];
    const next = reexports.get(file)?.get(name);
    return next ? origin(next) : key;
  };
  const callees = new Map<string, string[]>();
  for (const [key, body] of declarations) {
    const file = key.split("#")[0]!;
    const locals: [string, string][] = [...imports.get(file)!].map(([local, from]) => [local, origin(from)]);
    for (const other of declarations.keys()) if (other !== key && other.startsWith(`${file}#`)) locals.push([other.slice(file.length + 1), other]);
    callees.set(key, locals.filter(([local]) => {
      const id = local.replace(/\$/g, "\\$");
      // A call, a JSX type, or the declaration an alias of it.
      return new RegExp(String.raw`(?<![\w$.])(?<!\bnew\s+)(?<!\bfunction\s*)${id}\s*\(|\b(?:jsxs?|_nativeJsx)\(\s*${id}(?![\w$])|^\s*=\s*${id}\s*;`).test(body);
    }).map(([, from]) => from));
  }
  const reached = new Map<string, string>();
  for (const [key, body] of declarations) if (seed.test(body)) reached.set(key, "itself");
  for (let grew = true; grew;) {
    grew = false;
    for (const [key, called] of callees) {
      const hit = reached.has(key) ? undefined : called.find(from => reached.has(from) && !stops(from));
      if (hit) { reached.set(key, hit); grew = true; }
    }
  }
  const exported = new Map<string, string>();
  for (const name of reexports.get("index.ts")!.keys()) {
    const key = origin(`index.ts#${name}`);
    if (reached.has(key)) exported.set(name, `${key} via ${reached.get(key)}`);
  }
  return { reached, exported, callees };
}

/**
 * What core draws only when the app asks for it in a way the detector sees without the name: a
 * drawn menu bar (`app.menuBar`), toasts (`toast`), and the elements reconciler/intrinsics.ts
 * expands (`<img>` to an Image, `<select>` to a Select, …).
 */
const INTRINSICS = "reconciler/intrinsics.ts#";
const conditional = (key: string) => key === "menu-bar.ts#AppMenuBar" || key === "toast.ts#withToasts" || key.startsWith(INTRINSICS);
/** What reconciler/intrinsics.ts expands elements into that draws, by the element the detector knows draws it. */
const EXPANDED: Record<string, string> = {
  "components/image.ts#Image": "img", "components/svg.ts#Svg": "svg", "select.ts#Select": "select",
  "html-elements.ts#expandHtml": "details", "html-elements.ts#expandInput": "input",
  "media-element.ts#expandAudio": "audio", "media-element.ts#expandVideo": "video",
};

test("the detector knows every core export that draws an SVG or an image (packages/core/src)", () => {
  const svg = coreDrawers(/\b(?:jsxs?|_nativeJsx)\(\s*["']svg["']|\bjsxs?\(\s*["'](?:select|details|input|audio|video)["']/, conditional);
  const images = coreDrawers(/\b(?:jsxs?|_nativeJsx)\(\s*["'](?:image|img)["']/, conditional);
  // A new or changed component that draws one fails here: add it to CORE_SVG_EXPORTS or CORE_IMAGE_EXPORTS.
  expect([...svg.exported].filter(([name]) => !CORE_SVG_EXPORTS.includes(name) && !CORE_IMAGE_EXPORTS.includes(name))).toEqual([]);
  expect([...images.exported].filter(([name]) => !CORE_IMAGE_EXPORTS.includes(name))).toEqual([]);
  expect(["TitleBar", "Icon", "Select"].every(name => svg.exported.has(name)) && images.exported.has("Avatar")).toBe(true);
  for (const name of ["Button", "Window", "Text", "Input", "createApp"]) expect(svg.exported.has(name) || images.exported.has(name)).toBe(false);
  // What the elements expand into that draws: each by an element the detector knows.
  const expanded = new Set([svg, images].flatMap(({ reached, callees }) => [...callees].filter(([key]) => key.startsWith(INTRINSICS))
    .flatMap(([, called]) => called.filter(key => reached.has(key) && !key.startsWith(INTRINSICS)))));
  expect([...expanded].filter(key => !(key in EXPANDED))).toEqual([]);
  expect(expanded.size).toBe(Object.keys(EXPANDED).length);
  for (const element of Object.values(EXPANDED)) expect(drawn(`jsx("${element}", {})`)).toContain("svg");
  expect(IMAGE_ELEMENTS.every(element => drawn(`jsx("${element}", {})`).includes("images"))).toBe(true);
  expect(SVG_ELEMENTS.every(element => drawn(`jsx("${element}", {})`).includes("svg"))).toBe(true);
  expect(drawn(`app.menuBar([])`)).toEqual(["svg"]);
  expect(drawn(`import { toast } from "@tarve/core";`)).toEqual(["svg"]);
  // Each name the lists hold is a core export.
  const index = readFileSync(join(import.meta.dir, "src/index.ts"), "utf8");
  for (const name of [...CORE_SVG_EXPORTS, ...CORE_IMAGE_EXPORTS]) expect(new RegExp(String.raw`[{,]\s*${name}\s*[,}]`).test(index)).toBe(true);
});

// A Cargo configuration above the checkout naming a linker (a user's ~/.cargo/config.toml) would answer for it.
const noCargoHome = { CARGO_HOME: join(tmpdir(), "tarve-no-cargo-home") };
const machineLinker = userLinkerConfigured(join(import.meta.dir, "../../native/Cargo.toml"), noCargoHome);

test.skipIf(machineLinker)("a Windows x64 release library links through tarve-link.cmd in the link order, unless the developer chose a linker", () => {
  const folder = mkdtempSync(join(tmpdir(), "tarve-native-order-"));
  try {
    expect(orderNativeLink("linux-x64", folder, { ...noCargoHome })).toBeUndefined();
    expect(orderNativeLink("windows-x64", folder, { ...noCargoHome, CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER: "link.exe" })).toBeUndefined();
    expect(orderNativeLink("windows-x64", folder, { ...noCargoHome, CARGO_BUILD_TARGET: "x86_64-pc-windows-gnu" })).toBeUndefined();
    expect(orderNativeLink("windows-x64", join(folder, "50%"), { ...noCargoHome })).toBeUndefined();
    const env: NodeJS.ProcessEnv = { ...noCargoHome };
    const summary = orderNativeLink("windows-x64", folder, env);
    expect(env).toMatchObject({
      CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER: join(folder, "tarve-link", "tarve-link.cmd"),
      TARVE_LINK_SCRIPT: join(import.meta.dir, "rust-link.ts"),
      TARVE_LINK_KEYS: LINK_ORDER_KEYS,
      TARVE_LINK_OUTPUT: "tarve_native.dll",
    });
    expect(summary?.()).toEqual([]);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("a build says what its links did with the link order and warns when under 70% of the keys match", () => {
  const warning = "\nwarning: under 70% of native/link-order.keys match: make them again (bun scripts/link-order.ts)";
  expect(linkOrderSummary([
    { output: "C:/target/release/deps/tarve_native.dll", keys: 2000, matched: 1400, ordered: true },
    { output: "C:/target/release/deps/tarve_native.dll", keys: 2000, matched: 1399, ordered: true },
    { output: "C:/target/release/deps/tarve_native.dll", keys: 0, matched: 0, ordered: false, notice: "tarve_native.dll: linked without its link order, no link-order file native/link-order.keys" },
  ])).toEqual([
    "tarve_native.dll: linked by rust-lld in the link order, 1400 of 2000 keys matched (70%)",
    `tarve_native.dll: linked by rust-lld in the link order, 1399 of 2000 keys matched (69%)${warning}`,
    "tarve_native.dll: linked without its link order, no link-order file native/link-order.keys",
  ]);
});
