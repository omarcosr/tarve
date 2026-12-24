import { afterEach, describe, expect, test } from "bun:test";
import { elementStyle, generatedContent, parseCss, registerCss, resetCss } from "./css";
import { documentInstance as document, moveFocus, styleDependencies, type TElement } from "./dom";
import { build } from "./render";
import { parseSelectorList } from "./selectors";

function el(tag: string, attributes: Record<string, string> = {}, ...children: TElement[]): TElement {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  element.append(...children);
  return element;
}
const styleOf = (element: TElement) => elementStyle(element, (element.getAttribute("class") ?? "").split(/\s+/).filter(Boolean));
/** The style native gets for `element`: its props are reused until a change restyles it. */
const rendered = (element: TElement) => (build(element).props.style ?? {}) as Record<string, unknown>;
const ids = (elements: TElement[]) => elements.map(element => element.id);
/** The ids of the elements in `root` whose style `change` has recomputed on the next render. */
function restyledBy(root: TElement, change: () => void): string[] {
  const elements = [root, ...root.querySelectorAll("*")], versions = elements.map(element => element._attrVersion);
  change();
  return ids(elements.filter((element, index) => element._attrVersion !== versions[index]));
}

function sheet(css: string): void {
  resetCss();
  styleDependencies.forms = styleDependencies.focusHas = styleDependencies.earlierSiblings = false;
  styleDependencies.focus.length = 0;
  registerCss(parseCss(css));
}
afterEach(() => {
  moveFocus(null, true);
  sheet("");
});

describe("structural selectors", () => {
  test(":first-of-type, :last-of-type, :only-of-type, :nth-last-of-type() and :nth-child(of S) count the siblings they name", () => {
    const list = el("div", {}, el("p", { id: "p1" }), el("span", { id: "s1", class: "on" }), el("p", { id: "p2", class: "on" }),
      el("span", { id: "s2" }), el("p", { id: "p3", class: "on" }), el("b", { id: "b" }));
    const query = (selector: string) => ids(list.querySelectorAll(selector));
    expect(query("p:first-of-type")).toEqual(["p1"]);
    expect(query(":last-of-type")).toEqual(["s2", "p3", "b"]);
    expect(query(":only-of-type")).toEqual(["b"]);
    expect(query(":nth-last-of-type(2)")).toEqual(["s1", "p2"]);
    expect(query(":nth-child(2 of .on)")).toEqual(["p2"]);
    expect(query(":nth-last-child(1 of .on)")).toEqual(["p3"]);
    expect(query(":nth-child(odd of p)")).toEqual(["p1", "p3"]);
    // Selectors 4: one pseudo-class plus the most specific selector of S.
    expect(parseSelectorList(":nth-child(2 of #a, .b)")[0]!.specificity).toBe(110);
  });

  test(":is(), :not() and :has() count as their most specific argument, :where() as nothing", () => {
    // The examples of Selectors 4 §17, and `:has()` by the same rule.
    const specificity = (text: string) => parseSelectorList(text)[0]!.specificity;
    expect([":is(em, #foo)", ".qux:where(em, #foo#bar#baz)", ":nth-child(even of li, .item)", ":not(em, strong#foo)", "div:has(> .a .b)"].map(specificity))
      .toEqual([100, 10, 20, 101, 21]);
    sheet(".x:is(#a, .b) { order: 1 } .x.y.z { order: 2 }");
    expect(styleOf(el("div", { class: "x b y z" }))?.order).toBe(1);
  });

  test("an insert before an element, or a class change after it, restyles the type and `of S` positions it moves", () => {
    sheet(".list > p:first-of-type { opacity: 0.5 } .list > :nth-last-child(1 of .on) { order: 3 }");
    const first = el("p", { class: "on" }), second = el("p", { class: "on" });
    const list = el("div", { class: "list" }, first, second);
    expect([rendered(first).opacity, rendered(first).order, rendered(second).order]).toEqual([0.5, undefined, 3]);
    list.insertBefore(el("p"), first);
    expect(rendered(first).opacity).toBeUndefined();
    second.classList.remove("on");
    expect(rendered(first).order).toBe(3);
  });
});

describe("form pseudo-classes", () => {
  const is = (element: TElement, selector: string) => element.matches(selector);
  const type = (element: TElement, value: string) => (build(element).props.onChange as (value: string) => void)(value);

  test("required, type, pattern, min/max, step and length constraints decide :valid and :invalid", () => {
    sheet("input:invalid, textarea:invalid { opacity: 0.5 }");
    const name = el("input", { required: "", placeholder: "Name" });
    expect([is(name, ":placeholder-shown"), is(name, ":invalid"), is(name, ":user-invalid")]).toEqual([true, true, false]);
    name.value = "Ada";
    expect([is(name, ":placeholder-shown"), is(name, ":valid")]).toEqual([false, true]);
    expect([is(el("input", { required: "", disabled: "" }), ":invalid"), is(el("input", { required: "", readonly: "" }), ":valid")]).toEqual([false, false]);

    const email = el("input", { type: "email", value: "nope" });
    expect(is(email, ":invalid")).toBe(true);
    email.value = "ada@example.com";
    expect(is(email, ":valid")).toBe(true);
    expect(is(el("input", { type: "email", multiple: "", value: "a@b.c, d@e.f" }), ":valid")).toBe(true);
    expect([is(el("input", { type: "url", value: "example.com" }), ":invalid"), is(el("input", { type: "url", value: "https://example.com" }), ":valid")]).toEqual([true, true]);

    const code = el("input", { pattern: "[0-9]{3}", value: "12a" });
    expect(is(code, ":invalid")).toBe(true);
    code.value = "123";
    expect(is(code, ":valid")).toBe(true);
    // Browsers compile `pattern` with the `v` flag, which rejects `[\w-]`: it constrains nothing.
    expect(is(el("input", { pattern: "[\\w-]+", value: "!!" }), ":valid")).toBe(true);

    const age = el("input", { type: "number", min: "1", max: "10", value: "11" });
    expect([is(age, ":out-of-range"), is(age, ":invalid")]).toEqual([true, true]);
    age.value = "5";
    expect([is(age, ":in-range"), is(age, ":valid")]).toEqual([true, true]);
    age.value = "4.5";
    expect([is(age, ":in-range"), is(age, ":invalid")]).toEqual([true, true]);
    expect(is(el("input", { type: "number", step: "0.1", value: "0.3" }), ":valid")).toBe(true);
    const free = el("input", { type: "number", value: "3" });
    expect([is(free, ":in-range"), is(free, ":out-of-range")]).toEqual([false, false]);
    expect(is(el("input", { type: "date", min: "2026-01-01", value: "2025-12-31" }), ":out-of-range")).toBe(true);
    expect(is(el("input", { type: "month", min: "2026-03", value: "2026-02" }), ":out-of-range")).toBe(true);
    expect(is(el("input", { type: "week", max: "2026-W10", value: "2026-W11" }), ":out-of-range")).toBe(true);
    // A time range that wraps past midnight.
    expect([is(el("input", { type: "time", min: "22:00", max: "06:00", value: "23:30" }), ":in-range"),
      is(el("input", { type: "time", min: "22:00", max: "06:00", value: "12:00" }), ":out-of-range")]).toEqual([true, true]);

    // `maxlength` and `minlength` hold against what the user typed, not a script's value.
    const note = el("textarea", { maxlength: "3" });
    note.value = "abcd";
    expect(is(note, ":valid")).toBe(true);
    type(note, "abcde");
    expect([is(note, ":invalid"), is(note, ":user-invalid")]).toEqual([true, true]);
    const short = el("input", { minlength: "3" });
    type(short, "ab");
    expect(is(short, ":invalid")).toBe(true);
    type(short, "");
    expect(is(short, ":valid")).toBe(true);

    const select = el("select", { required: "" }, el("option", { value: "" }), el("option", { value: "x" }));
    expect(is(select, ":invalid")).toBe(true);
    select.value = "x";
    expect(is(select, ":valid")).toBe(true);
    const box = el("input", { type: "checkbox", required: "" });
    expect(is(box, ":invalid")).toBe(true);
    box.checked = true;
    expect(is(box, ":valid")).toBe(true);
  });

  test("radio groups, forms and fieldsets: :invalid, :indeterminate and :default", () => {
    const a = el("input", { type: "radio", name: "pick", required: "" }), b = el("input", { type: "radio", name: "pick" });
    const elsewhere = el("input", { type: "radio", name: "pick" });
    const field = el("input", { required: "" }), fieldset = el("fieldset", {}, field);
    const send = el("button"), later = el("button"), reset = el("button", { type: "reset" }), checked = el("input", { type: "checkbox", checked: "" });
    const form = el("form", {}, a, b, fieldset, reset, send, later, checked);
    el("div", {}, form, el("form", {}, elsewhere));
    expect([is(a, ":invalid"), is(b, ":invalid"), is(a, ":indeterminate"), is(elsewhere, ":valid")]).toEqual([true, true, true, true]);
    b.checked = true;
    expect([is(a, ":valid"), is(a, ":indeterminate"), is(elsewhere, ":indeterminate")]).toEqual([true, false, true]);
    expect([is(form, ":invalid"), is(fieldset, ":invalid")]).toEqual([true, true]);
    field.value = "x";
    expect([is(form, ":valid"), is(fieldset, ":valid")]).toEqual([true, true]);

    const mixed = el("input", { type: "checkbox" });
    mixed.indeterminate = true;
    expect([is(mixed, ":indeterminate"), is(el("progress"), ":indeterminate"), is(el("progress", { value: "0.5" }), ":indeterminate")]).toEqual([true, true, false]);
    expect([send, later, reset, checked, el("input", { type: "checkbox" }), el("option", { selected: "" })].map(element => is(element, ":default")))
      .toEqual([true, false, false, true, false, true]);
  });

  test(":read-write is an editable field or editable content; everything else is :read-only", () => {
    const span = el("span"), fixed = el("b", { contenteditable: "false" });
    el("div", { contenteditable: "" }, span, fixed);
    expect([el("input"), el("textarea"), span].map(element => is(element, ":read-write"))).toEqual([true, true, true]);
    expect([el("input", { readonly: "" }), el("input", { disabled: "" }), el("input", { type: "checkbox" }), fixed, el("p")].map(element => is(element, ":read-only")))
      .toEqual([true, true, true, true, true]);
  });

  test("typing, checking and submitting restyle what reads form state, through siblings, :has() and the form", () => {
    sheet(`
      input:placeholder-shown + label { opacity: 0.5 }
      .field:has(input:invalid) { order: 2 }
      form:invalid button { opacity: 0.75 }
      input:user-invalid { order: 5 }
      input:indeterminate { opacity: 0.25 }
      input:out-of-range { order: 7 }
    `);
    const input = el("input", { required: "", placeholder: "Name" }), label = el("label");
    const field = el("div", { class: "field" }, input, label), send = el("button");
    const form = el("form", {}, field, send);
    expect([rendered(label).opacity, rendered(field).order, rendered(send).opacity, rendered(input).order]).toEqual([0.5, 2, 0.75, undefined]);
    (build(form).props.onSubmit as () => void)();
    expect(rendered(input).order).toBe(5);
    type(input, "Ada");
    expect([rendered(label).opacity, rendered(field).order, rendered(send).opacity, rendered(input).order]).toEqual([undefined, undefined, undefined, undefined]);

    const a = el("input", { type: "radio", name: "pick" }), b = el("input", { type: "radio", name: "pick" });
    el("form", {}, a, b);
    expect(rendered(a).opacity).toBe(0.25);
    b.checked = true;
    expect(rendered(a).opacity).toBeUndefined();
    const mixed = el("input", { type: "checkbox" });
    expect(rendered(mixed).opacity).toBeUndefined();
    mixed.indeterminate = true;
    expect(rendered(mixed).opacity).toBe(0.25);
    const count = el("input", { type: "number", max: "3" });
    expect(rendered(count).order).toBeUndefined();
    count.value = "4";
    expect(rendered(count).order).toBe(7);
  });

  test("a keystroke restyles only when it changes a state a rule reads, and an attribute off the controls restyles no form", () => {
    sheet("input:invalid { opacity: 0.5 } .form .x { order: 1 } form:invalid .send { order: 2 }");
    const input = el("input", { id: "input", required: "" }), plain = el("div", { id: "plain" }), send = el("button", { id: "send", class: "send" });
    const form = el("form", { id: "form", class: "form" }, input, plain, el("div", { id: "row" }, el("span", { id: "cell" })), send);
    expect([rendered(input).opacity, rendered(send).order]).toEqual([0.5, 2]);
    expect(restyledBy(form, () => type(input, "a"))).toEqual(["input", "send"]);
    expect(restyledBy(form, () => type(input, "ab"))).toEqual([]);
    expect(restyledBy(form, () => plain.setAttribute("aria-busy", "true"))).toEqual(["plain"]);
    expect([rendered(input).opacity, rendered(send).order]).toEqual([undefined, undefined]);
  });

});

describe("element and tree pseudo-classes", () => {
  test(":open, :any-link, :link, :lang() and :dir() match as HTML defines; :visited and :target never do", () => {
    const is = (element: TElement, selector: string) => element.matches(selector);
    expect([is(el("details", { open: "" }), ":open"), is(el("dialog", { open: "" }), ":open"), is(el("details"), ":open")]).toEqual([true, true, false]);
    const link = el("a", { href: "#x", id: "x" });
    expect([":any-link", ":link", ":visited", ":target"].map(selector => is(link, selector))).toEqual([true, true, false, false]);
    expect([is(el("a"), ":any-link"), is(el("div", { href: "/" }), ":link"), is(link, ":not(:visited)")]).toEqual([false, false, true]);

    const p = el("p"), q = el("q", { lang: "de-Latn-DE" });
    el("div", { lang: "de-CH" }, p, q);
    expect([":lang(de)", ":lang(\"*-CH\")", ":lang(fr, de)", ":lang(en)", ":lang(de-DE)"].map(selector => is(p, selector))).toEqual([true, true, true, false, false]);
    expect([is(q, ":lang(de-DE)"), is(el("p"), ":lang(en)")]).toEqual([true, false]);

    const inner = el("span"), ltr = el("span", { dir: "ltr" });
    el("div", { dir: "rtl" }, inner, ltr);
    expect([is(inner, ":dir(rtl)"), is(inner, ":dir(ltr)"), is(ltr, ":dir(ltr)"), is(el("span"), ":dir(ltr)")]).toEqual([true, false, true, true]);
  });

  test("lang, dir, open and contenteditable changes restyle what :lang(), :dir(), :open and :read-write match", () => {
    sheet("p:lang(fr) { opacity: 0.5 } span:dir(rtl) { order: 1 } details:open { opacity: 0.25 } b:read-write { order: 4 }");
    const p = el("p"), span = el("span"), b = el("b"), details = el("details");
    const root = el("div", { lang: "en" }, p, span, b, details);
    const styles = () => [rendered(p).opacity, rendered(span).order, rendered(b).order, rendered(details).opacity];
    expect(styles()).toEqual([undefined, undefined, undefined, undefined]);
    root.setAttribute("lang", "fr");
    root.setAttribute("dir", "rtl");
    root.setAttribute("contenteditable", "");
    details.setAttribute("open", "");
    expect(styles()).toEqual([0.5, 1, 4, 0.25]);
  });

  test("a :visited or :target rule styles nothing; :link styles the elements with href", () => {
    sheet("a:link { opacity: 0.25 } a:visited { opacity: 0.5 } :target { order: 1 }");
    expect(styleOf(el("a", { href: "/x", id: "x" }))).toEqual({ opacity: 0.25 });
    expect(styleOf(el("a"))?.opacity).toBeUndefined();
  });
});

describe("interaction states", () => {
  test("an ancestor's :active is the native group press; its :focus and :focus-within restyle as focus moves", () => {
    sheet(`
      .title { opacity: 0.5 }
      .card:active .title { opacity: 1 }
      .card:active + .next { opacity: 1 }
      .field:focus-within .label { order: 2 }
      .a:focus + .b { order: 3 }
      .field:focus-visible .hint { order: 9 }
    `);
    const title = el("span", { class: "title" }), card = el("div", { class: "card" }, title), next = el("div", { class: "next" });
    el("div", {}, card, next);
    expect(styleOf(card)).toEqual({ group: true });
    expect(styleOf(title)).toEqual({ opacity: 0.5, groupActive: { opacity: 1 } });
    // A group's press shows inside it only: its sibling's rule has no native form.
    expect(styleOf(next)?.opacity).toBeUndefined();

    const input = el("input"), label = el("label", { class: "label" }), hint = el("p", { class: "hint" });
    const field = el("div", { class: "field" }, input, label, hint), a = el("button", { class: "a" }), b = el("div", { class: "b" });
    el("div", {}, field, a, b);
    const orders = () => [rendered(label).order, rendered(b).order, rendered(hint).order];
    expect(orders()).toEqual([undefined, undefined, undefined]);
    moveFocus(input, true);
    expect(orders()).toEqual([2, undefined, undefined]);
    moveFocus(a, true);
    expect(orders()).toEqual([undefined, 3, undefined]);
  });

  test("a focus move restyles only the subjects the focus rule reaches from the element it moved off or onto", () => {
    sheet(".field:focus-within .label { order: 2 } .a:focus + .b { order: 3 }");
    const input = el("input", { id: "input" }), label = el("label", { id: "label", class: "label" });
    const a = el("button", { id: "a", class: "a" }), b = el("div", { id: "b", class: "b" });
    const root = el("div", { id: "root" }, el("div", { id: "field", class: "field" }, input, label, el("span", { id: "hint" })),
      el("div", { id: "row" }, el("span", { id: "cell" })), el("p", { id: "outside", class: "label" }), a, b, el("div", { id: "later", class: "b" }));
    expect(restyledBy(root, () => moveFocus(input, true))).toEqual(["label"]);
    expect(rendered(label).order).toBe(2);
    expect(restyledBy(root, () => moveFocus(a, true))).toEqual(["label", "b"]);
    expect([rendered(label).order, rendered(b).order]).toEqual([undefined, 3]);
  });

  test("focus in :has() restyles the ancestors, and :focus/:focus-within match the focused element in queries", () => {
    sheet(".field:has(input:focus) { order: 2 }");
    const input = el("input"), field = el("div", { class: "field" }, input);
    expect(rendered(field).order).toBeUndefined();
    moveFocus(input, true);
    expect(rendered(field).order).toBe(2);
    expect([input.matches(":focus"), field.matches(":focus-within"), field.matches(":focus"), field.querySelector(":focus") === input, input.matches(":hover")])
      .toEqual([true, true, false, true, false]);
  });

  test("a :has() that form state, focus or a class decides restyles the descendants and siblings it styles", () => {
    sheet(".card:has(input:invalid) .btn { opacity: 0.5 } .card:has(.on) .btn { order: 3 } .box:has(input:focus) + .hint { order: 2 }");
    const input = el("input", { required: "" }), flag = el("span"), btn = el("button", { class: "btn" });
    const focusable = el("input"), hint = el("p", { class: "hint" });
    el("div", {}, el("div", { class: "card" }, input, flag, btn), el("div", { class: "box" }, focusable), hint);
    const styles = () => [rendered(btn).opacity, rendered(btn).order, rendered(hint).order];
    expect(styles()).toEqual([0.5, undefined, undefined]);
    input.value = "x";
    flag.classList.add("on");
    moveFocus(focusable, true);
    expect(styles()).toEqual([undefined, 3, 2]);
  });

  test(":hover:not(:disabled) and :is(:hover, :focus) in the subject give its native states", () => {
    sheet(".btn:hover:not(:disabled) { opacity: 0.5 } .btn:is(:hover, :focus) { color: red } .tag:is(:hover, .on) { opacity: 0.25 }");
    const button = el("button", { class: "btn" });
    expect(styleOf(button)).toEqual({ hover: { opacity: 0.5, color: "red" }, focus: { color: "red" } });
    button.setAttribute("disabled", "");
    expect(styleOf(button)).toEqual({ hover: { color: "red" }, focus: { color: "red" } });
    const tag = el("span", { class: "tag" });
    expect(styleOf(tag)).toEqual({ hover: { opacity: 0.25 } });
    tag.classList.add("on");
    expect(styleOf(tag)).toEqual({ opacity: 0.25 });
  });
});

describe("pseudo-elements", () => {
  test("::selection colours the selection; ::before and ::after take their element's hover, press and focus", () => {
    sheet(`
      .x::selection { background-color: #0000ff; color: red }
      .x::before { content: "*"; opacity: 0.5 }
      .x:hover::before { opacity: 1 }
      .x:active::before { color: red }
      .x::after { content: "!" }
      .x:focus::after { opacity: 0.25 }
      .y::before { content: "-" }
      .y::before:hover { opacity: 1 }
      .field:focus::placeholder { color: #888888 }
    `);
    const x = el("div", { class: "x" });
    expect(styleOf(x)).toEqual({ selectionColor: "#0000ff", group: true });
    expect(generatedContent(x)).toEqual({ before: { text: "*", style: { opacity: 0.5, groupHover: { opacity: 1 }, groupActive: { color: "red" } } }, after: { text: "!", style: {} } });
    moveFocus(x, true);
    expect(generatedContent(x)?.after).toEqual({ text: "!", style: { opacity: 0.25 } });
    expect(generatedContent(el("div", { class: "y" }))).toEqual({ before: { text: "-", style: { hover: { opacity: 1 } } } });
    expect(styleOf(el("input", { class: "field" }))).toEqual({ focus: { placeholderColor: "#888888" } });
  });
});
