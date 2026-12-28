// The Rust side's text children must be the strings the TSX side's JSX transform makes of the same
// markup; the reactive check's values keep their shape.   bun test rust/parity/emit.test.ts
import { expect, test } from "bun:test";
import { classOf, mutate, parseValue, printValue, rustBinding, rustPhases, tsPhases, vary } from "./lib/reactive";
import { jsxAttribute, jsxText, rustString } from "./lib/rust-emit";

/** The text children Bun's own JSX transform makes of `<x>{raw}</x>`. */
function transformed(raw: string): string[] {
  const transpiler = new Bun.Transpiler({ loader: "tsx", tsconfig: { compilerOptions: { jsx: "react", jsxFactory: "h" } } });
  const code = transpiler.transformSync(`export const out = <x>${raw}</x>;`);
  const body = code.replace(/^export\s+const\s+out\s*=\s*/m, "return ").replace(/export\s*\{[^}]*\};?/g, "");
  const children = new Function("h", body)((_: unknown, __: unknown, ...rest: unknown[]) => rest) as unknown[];
  return children.filter((child): child is string => typeof child === "string");
}

const cases = [
  "plain", " ", "  two  spaces  ", "a\n  b", "\n  leading line\n", "a \n \n b", "tab\there", "x\n\t\ty", "&amp; &lt;tag&gt; &quot;q&quot; &#65;&#x42;",
  "  \n  ", "end ", " start", "line one\n   \n   line two  \n", "&lt;summary> &copy; &hearts; &mdash; &nbsp;x &bogus;",
];
for (const raw of cases) {
  test(`text ${JSON.stringify(raw)}`, () => {
    const want = transformed(raw);
    const got = jsxText(raw);
    expect(got ? [got] : []).toEqual(want);
  });
}

test("attribute strings decode their entities as TSX does", () => {
  expect(jsxAttribute(`"a &amp; &lt;summary&gt; &copy; &#65;"`)).toBe("a & <summary> © A");
  expect(jsxAttribute(`'it&apos;s \\n'`)).toBe("it's \\n");
});

test("Rust string literals escape what rustc needs", () => {
  expect(rustString(`a"b\\c\nd\te\u0001`)).toBe(`"a\\"b\\\\c\\nd\\te\\u{1}"`);
  expect(rustString("שלום 😀 •")).toBe(`"שלום 😀 •"`);
});

test("a reactive case's second value keeps the first's shape", () => {
  const b = (text: string, language: "ts" | "rust" = "rust") => { const v = mutate(parseValue(text), language); return v && printValue(v); };
  expect(b(`[{ id: 1, name: "a", size: 3 }]`)).toBe(`[{ id: 2, name: "a", size: 3 }]`);
  expect(b(`[{ value: "a", label: "A" }]`)).toBe(`[{ value: "a", label: "A-b" }]`);
  expect(b(`"#ff0000"`)).toBe(`"#0000ff"`);
  expect(b(`"2024-02-29"`)).toBe(`"2024-03-01"`);
  expect(b(`true`)).toBe(`false`);
  expect(b(`<Text>"sweep"</Text>`)).toBe(`<Text>"sweep-b"</Text>`);
  expect(b(`<Text>sweep</Text>`, "ts")).toBe(`<Text>sweep-b</Text>`);
  expect(b(`create_ref()`)).toBeUndefined();
});

test("a reactive case binds each kind of value as view! would take it in place", () => {
  const bind = (prop: string, a: string, b: string) => { const [x, y] = [parseValue(a), parseValue(b)]; return rustBinding(prop, classOf(prop, x), x, y, "Tag"); };
  const k = (name: string) => `{ ::tarve::__private::key("${name}") }`;
  expect(bind("size", `2`, `3`)).toBe(`bind(__phase, 2, 3)`);
  expect(bind("style", `{ padding: 4 }`, `{ padding: 5 }`)).toBe(`bind(__phase, phase_style(|s| s.set(style_key("padding"), 4)), phase_style(|s| s.set(style_key("padding"), 5)))`);
  expect(bind("glass", `{ tint: "#f00", size: { w: 2 } }`, `{ tint: "#f00", size: { w: 3 } }`)).toBe(`bind(__phase, object_value::<${k("glass")}, _, _>(Tag, |o| o.tint("#f00").__object::<${k("size")}, _>(|o| o.w(2))), object_value::<${k("glass")}, _, _>(Tag, |o| o.tint("#f00").__object::<${k("size")}, _>(|o| o.w(3))))`);
  expect(bind("options", `[{ value: "a" }, "b"]`, `[{ value: "c" }, "b"]`)).toBe(`bind(__phase, list_value::<${k("options")}, _, _>(Tag, |l| l.item(|o| o.value("a")).value("b")), list_value::<${k("options")}, _, _>(Tag, |l| l.item(|o| o.value("c")).value("b")))`);
  expect(bind("className", `"p-2"`, `"p-4"`)).toBe(`move || if __phase.get() == 0 { "p-2" } else { "p-4" }`);
  expect(bind("empty", `<Text>"a"</Text>`, `<Text>"b"</Text>`)).toBe(`move || if __phase.get() == 0 { <Text>"a"</Text> } else { <Text>"b"</Text> }`);
  // A prop typed as a style is written as `style` is.
  const [x, y] = [parseValue(`{ padding: 4 }`), parseValue(`{ padding: 5 }`)];
  expect(rustBinding("contentStyle", classOf("contentStyle", x, true), x, y, "Tag")).toBe(`bind(__phase, phase_style(|s| s.set(style_key("padding"), 4)), phase_style(|s| s.set(style_key("padding"), 5)))`);
  // A map prop's object literal: its keys data, as `view!` writes it.
  const [u, v] = [parseValue(`{ time: 1, color: { r: 2 } }`), parseValue(`{ time: 2, color: { r: 2 } }`)];
  expect(rustBinding("uniforms", classOf("uniforms", u, false, true), u, v, "Tag")).toBe(`bind(__phase, map_value::<${k("uniforms")}, _, _>(Tag, |m| m.__entry("time", 1).__entry_object("color", |o| o.r(2))), map_value::<${k("uniforms")}, _, _>(Tag, |m| m.__entry("time", 2).__entry_object("color", |o| o.r(2))))`);
  // A value per phase: each value past the first in the phases it holds.
  const phases = (prop: string, values: string[]) => rustPhases(prop, "scalar", values.map(parseValue), "Tag");
  expect(phases("gap", [`2`, `2`, `3`, `3`, `2`])).toBe(`bind_in(__phase, &[2, 3], 2, 3)`);
  expect(phases("items", [`[1, 2, 3]`, `[3, 1]`, `[2, 3, 1]`])).toBe(`bind_in(__phase, &[2], bind_in(__phase, &[1], [1, 2, 3], [3, 1]), [2, 3, 1])`);
  expect(phases("class", [`"p-2"`, `"p-4"`, `"p-2"`])).toBe(`move || match __phase.get() { 1 => "p-4", _ => "p-2" }`);
  expect(tsPhases([`2`, `2`, `3`].map(parseValue))).toBe(`[2, 2, 3][p.value]`);
});

test("another item of a list changes what names it, not its kind", () => {
  expect(printValue(vary(parseValue(`{ value: "a", label: "A", variant: "outline", n: 1 }`), 2))).toBe(`{ value: "a-b-b", label: "A-b-b", variant: "outline", n: 1 }`);
  expect(printValue(vary(parseValue(`"x"`), 1))).toBe(`"x-b"`);
  expect(printValue(vary(parseValue(`4`), 2))).toBe(`6`);
});
