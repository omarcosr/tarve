import { expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { detectNativeFeatures, LINK_ORDER_KEYS, linkOrderSummary, nativeFeaturesFor, orderNativeLink, parseNativeFeatures, pickNativeVariant, variantFeatures } from "./native-features";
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
  expect(nativeFeaturesFor(`jsx("video", { src: "clip.mp4" })`, "win32").features).toEqual(["media"]);
  expect(nativeFeaturesFor(`jsx("img", { src: "https://example.com/a.png" })`, "win32").features).toEqual(["net"]);
  expect(nativeFeaturesFor(`jsx("svg", { xmlns: "http://www.w3.org/2000/svg" })`, "win32").features).toEqual([]);
  expect(nativeFeaturesFor(`import { Image } from "@tarve/core";\nconst cover = "https://example.com/c.jpg";`, "win32").features).toEqual(["net"]);
});

test("a 3D scene pulls scene3d, which only the full library carries", () => {
  expect(nativeFeaturesFor(`import { Scene, Mesh } from "@tarve/core";`, "win32").features).toEqual(["scene3d"]);
  expect(nativeFeaturesFor(`jsx("scene", { children: jsx("mesh", { geometry: { type: "box" } }) })`, "win32").features).toEqual(["scene3d"]);
  // "light" and "group" are also a theme and a control role: they alone are no scene.
  expect(nativeFeaturesFor(`jsx(View, { appearance: "light", control: { role: "group" } })`, "win32").features).toEqual([]);
  expect(pickNativeVariant(["scene3d"], "win32")).toBeUndefined();
});

test("URLs the app only fetches or lists need no native net (#19)", () => {
  const source = `import { Button, Text } from "@tarve/core";\nconst mirrors = ["https://example.com/redis.zip"];\nawait fetch(mirrors[0]);`;
  expect(nativeFeaturesFor(source, "win32").features).toEqual([]);
});

test("explicit feature lists are validated", () => {
  expect(parseNativeFeatures(undefined)).toBe("auto");
  expect(parseNativeFeatures("all")).toBe("all");
  expect(parseNativeFeatures("net, media")).toEqual(["net", "media"]);
  expect(parseNativeFeatures("core")).toEqual([]);
  expect(parseNativeFeatures("none")).toEqual([]);
  expect(() => parseNativeFeatures("gpu")).toThrow(/Unknown native feature/);
});

test("examples resolve to the features they use", async () => {
  const examples = join(import.meta.dir, "../../examples");
  expect((await detectNativeFeatures(join(examples, "counter/counter.tsx"), "win32")).features).toEqual([]);
  expect((await detectNativeFeatures(join(examples, "rich-content/rich-content.tsx"), "win32")).features).toContain("markdown");
  expect((await detectNativeFeatures(join(examples, "video/video.tsx"), "win32")).features).toContain("media");
});

test("the smallest prebuilt variant covering the app is picked", () => {
  expect(pickNativeVariant([], "win32")?.name).toBe("core");
  expect(pickNativeVariant(["markdown"], "win32")?.name).toBe("rich");
  expect(pickNativeVariant(["net"], "win32")?.name).toBe("media");
  expect(pickNativeVariant(["syntax", "media"], "win32")?.name).toBe("rich-media");
  expect(pickNativeVariant(["vello-gpu"], "win32")).toBeUndefined();
  expect(pickNativeVariant(["vello-gpu"], "linux")?.name).toBe("core");
  expect(variantFeatures({ name: "rich", features: ["syntax", "markdown"] }, "linux")).toEqual(["vello-gpu", "syntax", "markdown"]);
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
