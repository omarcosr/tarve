// TSX markup to `view!` markup, by the compiler's syntax tree. Only mechanical rewrites; anything
// else throws with the source line, so a fixture stays inside what both sides read the same way:
//   text children          -> "quoted" (JSX whitespace rules applied first)
//   (a, b) => body         -> move |a, b| body  (padded to the arity the prop's type expects, or a
//                             shared handler's Rust setter: `onClick={() => {}}` -> `move |_| {}`)
//   prop={<X/>}            -> prop={move |_, _| <X/>}  (when the prop also takes a function with parameters)
//   <Table data={[{ name: "Ann" }]}> -> <Table<TableItem0> …> + tarve::record! { pub struct TableItem0 { pub name: String } }
//                             (a generic component's type argument Rust cannot infer, as TypeScript inferred it)
//   s.value / s.value = e  -> s.get() / s.set(e)   (s: a signal made in the scenario's setup)
//   s.value += e, s.value++-> s.update(|v| *v += e)
//   {expr reading s.value} -> {move || expr}      (reactive, as `{count}` binds a signal)
//   computed(() => e)      -> move || e
//   xs.map(x => …)         -> xs.iter().map(|x| …);  Array.from({ length: n }, (_, i) => …) -> (0..n).map(|i| …)
//   createRef(), String(x) -> create_ref(), x.to_string()  (core functions in snake_case)
//   new Path2D(), new Path2D(d) -> Path2D::new(), Path2D::from_svg(d)
//   ctx.fillRect(1, 2)     -> ctx.fill_rect(1.0, 2.0); ctx.lineWidth = 3 -> ctx.set_line_width(3.0)
//                             (methods of core classes, e.g. a canvas context: snake_case, f64 numbers,
//                             instances of core classes by reference, a Rust method per overload with
//                             what TypeScript leaves out written: ctx.fill(path) -> ctx.fill_path(&path, "nonzero"),
//                             and a Result unwrapped where TypeScript throws: ctx.createLinearGradient(…) -> ctx.create_linear_gradient(…).unwrap())
//   const x = e;           -> let x = e;        a ? b : c (in code) -> if a { b } else { c }
//   ===, !==               -> ==, !=           Math.PI -> std::f64::consts::PI, xs.length -> xs.len()
import type { Ast } from "./project";

type Node = any;

export interface EmitEnv {
  ast: Ast;
  checker: any;
  api: any;
  source: Node;
  /** Function names @tarve/core exports (written snake_case in Rust). */
  functions: Set<string>;
  /** Class names @tarve/core exports: their instances' methods and properties are host API calls. */
  classes: Set<string>;
  /**
   * The structs a module declares for object types TypeScript inferred as a generic component's
   * type argument (Table's data, DataGrid's rows), by the type's text: `tarve::record!` declarations.
   */
  records?: Map<string, { name: string; declaration: string }>;
  /**
   * The handlers every element-backed tag takes (Rust's shared setters, ported from the intrinsic
   * `div`'s), by name, with the parameters they pass: a handler given to one is padded to them even
   * where the tag's own TSX type passes fewer (`Scene`'s `onClick: () => void`).
   */
  sharedHandlers?: Map<string, number>;
  /**
   * Components generic in Rust (`Slider<N>`), with their type parameter count: where the markup
   * leaves Rust to infer them, `tagPath` names the tag as the runtime lists it, `()` each.
   */
  rustGenerics?: Map<string, number>;
}

/** The sweep's change to one element: its attributes, and children in place of its own (or for one written self-closing). */
/** `leftOut`: the base's prop the attributes leave out (an absent case's fresh render). */
export interface AttrOverride { node: Node; attrs: { name: string; ts: string; rust: string }[]; children?: string; leftOut?: string }

const snake = (name: string) => name.replace(/([a-z0-9])([A-Z])/g, "$1_$2").replace(/([A-Z])([A-Z][a-z])/g, "$1_$2").toLowerCase();

/** Core class methods that throw in TypeScript and give a `Result` in Rust (the gradients: HTML's TypeError on numbers that are not finite). */
const THROWING_HOST_METHODS = new Set(["createLinearGradient", "createRadialGradient", "createConicGradient"]);

export function rustString(value: string): string {
  let out = '"';
  for (const ch of value) {
    const code = ch.codePointAt(0)!;
    if (ch === "\\") out += "\\\\";
    else if (ch === '"') out += '\\"';
    else if (ch === "\n") out += "\\n";
    else if (ch === "\r") out += "\\r";
    else if (ch === "\t") out += "\\t";
    else if (code < 0x20 || code === 0x7f) out += `\\u{${code.toString(16)}}`;
    else out += ch;
  }
  return out + '"';
}

// Text and attribute strings as TSX reads them: through Bun's own JSX transform, which trims and
// joins the lines of a text and decodes its HTML entities (`&copy;`, `&#65;`, `&lt;` …) as it does.
const transpiler = new Bun.Transpiler({ loader: "tsx", tsconfig: { compilerOptions: { jsx: "react", jsxFactory: "h" } } });
const read = new Map<string, { props: Record<string, unknown> | null; children: unknown[] }>();
function asTsxReads(markup: string): { props: Record<string, unknown> | null; children: unknown[] } {
  let found = read.get(markup);
  if (!found) {
    const code = transpiler.transformSync(`export const out = ${markup};`);
    const body = code.replace(/^export\s+const\s+out\s*=\s*/m, "return ").replace(/export\s*\{[^}]*\};?/g, "");
    found = new Function("h", body)((_: unknown, props: Record<string, unknown> | null, ...children: unknown[]) => ({ props, children }));
    read.set(markup, found!);
  }
  return found!;
}

/** The text a JSX text child is, as Bun's JSX transform reads it: lines trimmed, line breaks dropped, entities decoded. */
export function jsxText(raw: string): string {
  const [text] = asTsxReads(`<x>${raw}</x>`).children;
  return typeof text === "string" ? text : "";
}

/** A JSX attribute's string (`"a &amp; b"`, quotes included) as Bun's JSX transform reads it. */
export function jsxAttribute(quoted: string): string {
  return String(asTsxReads(`<x a=${quoted} />`).props!.a);
}

export class RustEmitter {
  private K: Record<string, number>;
  /** Signals the scenario's setup made. */
  readonly signals = new Set<string>();
  /** Identifiers bound to instances of core classes in the code being emitted. */
  private hosts = new Set<string>();
  /** Parameters of the closures being emitted: a row may come by reference, so a string read off one is cloned. */
  private params = new Set<string>();
  /** Numbers are written as f64 literals (arguments of host calls). */
  private floats = false;
  override: AttrOverride | undefined;

  constructor(private env: EmitEnv) {
    this.K = env.ast.SyntaxKind as unknown as Record<string, number>;
  }

  private is(node: Node, ...kinds: string[]): boolean {
    return kinds.some(kind => node?.kind === this.K[kind]);
  }

  private fail(node: Node, why: string): never {
    const source = this.env.source;
    const { line, character } = source.getLineAndCharacterOfPosition(node.getStart(source));
    throw new Error(`${source.fileName}:${line + 1}:${character + 1}: ${why}: ${node.getText(source).slice(0, 120)}`);
  }

  text(node: Node): string {
    return node.getText(this.env.source);
  }

  // ---- markup -------------------------------------------------------------------------------

  markup(node: Node): string {
    if (this.is(node, "ParenthesizedExpression")) return this.markup(node.expression);
    if (this.is(node, "JsxElement")) {
      const open = node.openingElement;
      const tag = this.text(open.tagName);
      const children = this.override?.node === open && this.override.children !== undefined ? this.override.children : this.children(node.children);
      return `<${tag}${this.typeArguments(open, tag)}${this.attributes(open)}>${children}</${tag}>`;
    }
    if (this.is(node, "JsxSelfClosingElement")) {
      const tag = this.text(node.tagName);
      const args = this.typeArguments(node, tag);
      if (this.override?.node === node && this.override.children !== undefined) return `<${tag}${args}${this.attributes(node)}>${this.override.children}</${tag}>`;
      return `<${tag}${args}${this.attributes(node)} />`;
    }
    if (this.is(node, "JsxFragment")) return `<>${this.children(node.children)}</>`;
    return this.expr(node, "markup");
  }

  /** The Rust path of the tag `open` names: `::tarve::elements::div`, `Button`, `Table::<TableItem0>`, `Slider::<()>`. */
  tagPath(open: Node): string {
    const tag = this.text(open.tagName);
    if (!/^[A-Z]/.test(tag)) return `::tarve::elements::${tag.replace(/[-:]/g, "_")}`;
    const args = this.typeArguments(open, tag);
    if (args) return `${tag}::${args}`;
    const count = this.env.rustGenerics?.get(tag);
    return count ? `${tag}::<${Array(count).fill("()").join(", ")}>` : tag;
  }

  /**
   * `<T>` for a generic component (its resolved signature instantiates one with type parameters) whose type
   * argument Rust cannot infer from the markup: one TypeScript inferred as an object type (a struct
   * the module declares, `tarve::record!`), or as `unknown`/`never` (`()`, nothing). Arguments
   * Rust infers as TypeScript did (numbers, strings from literals) are left to it, unless the
   * override leaves out a prop whose type is written with them (`leftOut`: `List`'s `items`).
   */
  private typeArguments(open: Node, tag: string): string {
    if (!/^[A-Z]/.test(tag)) return "";
    const { checker } = this.env;
    const signature = checker.getResolvedSignature(open);
    if (!signature?.getTarget()?.getTypeParameters().length) return "";
    const props = checker.getParameterType(signature, 0);
    if (!props.isTypeReference()) this.fail(open, `generic <${tag}> takes ${checker.typeToString(props)}, not its props type of its type parameters`);
    const args: any[] = checker.getTypeArguments(props);
    const shown = args.map((type: any) => checker.typeToString(type) as string);
    if (!this.typingLeftOut(open, signature, props) && !shown.some(text => text === "unknown" || text === "never" || text.startsWith("{"))) return "";
    return `<${args.map((type: any, index: number) => this.rustType(type, shown[index]!, tag, open)).join(", ")}>`;
  }

  /** Whether the override leaves out a prop whose declared type names the component's type parameters. */
  private typingLeftOut(open: Node, signature: any, props: any): boolean {
    const leftOut = this.override?.node === open ? this.override.leftOut : undefined;
    if (leftOut === undefined) return false;
    const { checker } = this.env;
    const declared = checker.getParameterType(signature.getTarget(), 0);
    const member = (type: any) => checker.getPropertyOfType(type, leftOut);
    if (!member(declared) || !member(props)) this.fail(open, `<${this.text(open.tagName)}> has no prop ${leftOut}`);
    return checker.typeToString(checker.getTypeOfSymbol(member(declared))) !== checker.typeToString(checker.getTypeOfSymbol(member(props)));
  }

  /** A type argument in Rust (see `typeArguments`). */
  private rustType(type: any, shown: string, tag: string, at: Node): string {
    const scalars: Record<string, string> = { unknown: "()", never: "()", number: "f64", string: "String", boolean: "bool" };
    if (scalars[shown]) return scalars[shown]!;
    if (!shown.startsWith("{")) this.fail(at, `type argument ${shown} has no mechanical Rust form`);
    const records = this.env.records;
    if (!records) this.fail(at, "a record type needs the module's record table");
    const known = records.get(shown);
    if (known) return known.name;
    const { checker } = this.env;
    const fields = checker.getPropertiesOfType(type).map((field: any) => {
      const text = checker.typeToString(checker.getTypeOfSymbol(field)) as string;
      const rust = scalars[text];
      if (!rust || rust === "()") this.fail(at, `field ${field.name}: ${text} of a record has no mechanical Rust form`);
      return `pub ${field.name}: ${rust}`;
    });
    const name = `${tag}Item${records.size}`;
    records.set(shown, { name, declaration: `tarve::record! {\n    /// \`${shown}\`, as TypeScript inferred it.\n    pub struct ${name} { ${fields.join(", ")} }\n}\n` });
    return name;
  }

  private children(children: readonly Node[]): string {
    const out: string[] = [];
    for (const child of children) {
      if (this.is(child, "JsxText")) {
        const value = jsxText(child.text);
        if (value) out.push(rustString(value));
      } else if (this.is(child, "JsxExpression")) {
        if (child.expression) out.push(`{${this.slot(child.expression)}}`);
      } else out.push(this.markup(child));
    }
    return out.join("");
  }

  private attributes(open: Node): string {
    if (this.override && this.override.node === open) {
      return this.override.attrs.map(attr => " " + attr.rust).join("");
    }
    let out = "";
    for (const attr of open.attributes.properties) out += " " + this.attribute(attr);
    return out;
  }

  attribute(attr: Node): string {
    if (this.is(attr, "JsxSpreadAttribute")) this.fail(attr, "spread attributes have no view! form");
    const name = this.text(attr.name);
    const init = attr.initializer;
    if (!init) return name;
    if (this.is(init, "StringLiteral")) return `${name}=${rustString(jsxAttribute(this.text(init)))}`;
    if (this.is(init, "JsxExpression")) {
      const made = this.renderedLater(init.expression);
      if (made) return `${name}={${made}}`;
      return `${name}={${this.slot(init.expression)}}`;
    }
    return `${name}={${this.markup(init)}}`;
  }

  /**
   * An element given to a prop that also takes a function making one from what it passes
   * (`fallback: Child | ((error, reset) => Child)`): that function, `move |_, _| <X/>`. TSX renders
   * the element only when it shows; Rust markup builds a value at once, and the Rust prop takes the
   * function, whose parameters a closure cannot leave out.
   */
  private renderedLater(expression: Node): string | undefined {
    const inner = this.unparen(expression);
    if (!this.is(inner, "JsxElement") && !this.is(inner, "JsxSelfClosingElement") && !this.is(inner, "JsxFragment")) return undefined;
    const count = this.arity(inner)?.count ?? 0;
    if (count < 1) return undefined;
    return `move |${Array.from({ length: count }, () => "_").join(", ")}| ${this.markup(inner)}`;
  }

  /** A `{…}` in markup: a signal binds, an expression reading one becomes reactive. */
  private slot(expression: Node): string {
    const inner = this.unparen(expression);
    if (this.is(inner, "Identifier") && this.signals.has(inner.text)) return inner.text;
    if (!this.is(inner, "ArrowFunction") && this.readsSignal(inner)) return `move || ${this.expr(inner, "markup")}`;
    return this.expr(expression, "markup");
  }

  /**
   * What Rust type a child expression is written as: markup a node, a Fragment a tuple of its
   * children's (its own type: none other is the same), a literal a `&str`, other text a `String`,
   * else its TS type.
   */
  private childKind(node: Node): string {
    const inner = this.unparen(node);
    if (this.is(inner, "JsxFragment", "JsxElement", "JsxSelfClosingElement")) return "markup";
    if (this.is(inner, "StringLiteral", "NoSubstitutionTemplateLiteral")) return "str";
    if (this.isString(inner)) return "string";
    const type = this.env.checker.getTypeAtLocation(inner);
    return type ? this.env.checker.typeToString(type) : "unknown";
  }

  private isString(node: Node): boolean {
    const type = this.env.checker.getTypeAtLocation(node);
    const shown = type ? this.env.checker.typeToString(type) : "";
    return shown === "string" || /^["`]/.test(shown);
  }

  /** The operands of a string concatenation `a + b + c`. */
  private concatenated(node: Node): Node[] {
    const inner = this.unparen(node);
    if (this.is(inner, "BinaryExpression") && this.text(inner.operatorToken) === "+" && this.isString(inner)) {
      return [...this.concatenated(inner.left), ...this.concatenated(inner.right)];
    }
    return [node];
  }

  private unparen(node: Node): Node {
    while (this.is(node, "ParenthesizedExpression")) node = node.expression;
    return node;
  }

  private readsSignal(node: Node): boolean {
    if (this.is(node, "ArrowFunction")) return false;
    if (this.is(node, "PropertyAccessExpression") && this.text(node.name) === "value" && this.is(node.expression, "Identifier") && this.signals.has(node.expression.text)) return true;
    let found = false;
    node.forEachChild((child: Node) => { if (!found && this.readsSignal(child)) found = true; });
    return found;
  }

  // ---- code ---------------------------------------------------------------------------------

  statement(node: Node): string {
    if (this.is(node, "VariableStatement")) {
      return node.declarationList.declarations.map((decl: Node) => {
        if (!this.is(decl.name, "Identifier")) this.fail(decl, "destructuring has no mechanical Rust form");
        const name = decl.name.text;
        const init = decl.initializer && this.unparen(decl.initializer);
        if (init && this.is(init, "CallExpression") && this.is(init.expression, "Identifier") && init.expression.text === "signal") this.signals.add(name);
        if (init && this.isHostValue(init)) this.hosts.add(name);
        // A `T | undefined` signal holds an `Option<T>`: `Some(…)` (a `String` for a string), `None`
        // while undefined; what sets it later (an `onValueChange`'s `string | undefined`) is one.
        if (init && this.signals.has(name) && this.holdsUndefined(decl.name)) {
          const value = init.arguments[0];
          if (!value || (this.is(value, "Identifier") && value.text === "undefined")) return `let ${name} = signal(None);`;
          const held = this.isString(value) ? `String::from(${this.expr(value, "code")})` : this.expr(value, "code");
          return `let ${name} = signal(Some(${held}));`;
        }
        // A string signal holds a `String`: what sets it later (an `onValueChange`'s value) is one.
        const text = init && this.signals.has(name) && init.arguments.length === 1 && this.isString(init.arguments[0]);
        if (text) return `let ${name} = signal(String::from(${this.expr(init.arguments[0], "code")}));`;
        return `let ${name}${init ? " = " + this.expr(decl.initializer, "code") : ""};`;
      }).join(" ");
    }
    if (this.is(node, "ExpressionStatement")) return this.expr(node.expression, "code") + ";";
    if (this.is(node, "ReturnStatement")) return node.expression ? `return ${this.expr(node.expression, "code")};` : "return;";
    if (this.is(node, "IfStatement")) {
      const otherwise = node.elseStatement ? ` else ${this.block(node.elseStatement)}` : "";
      return `if ${this.expr(node.expression, "code")} ${this.block(node.thenStatement)}${otherwise}`;
    }
    if (this.is(node, "Block")) return this.block(node);
    if (this.is(node, "EmptyStatement")) return "";
    this.fail(node, "statement without a mechanical Rust form");
  }

  private block(node: Node): string {
    if (this.is(node, "IfStatement")) return this.statement(node);
    const statements = this.is(node, "Block") ? node.statements : [node];
    const body = statements.map((s: Node) => this.statement(s)).filter(Boolean).join(" ");
    return body ? `{ ${body} }` : "{}";
  }

  /** Whether the signal declared as `name` holds `T | undefined` (`Signal<string | undefined>`). */
  private holdsUndefined(name: Node): boolean {
    const { checker } = this.env;
    const type = checker.getTypeAtLocation(name);
    const [held] = type ? checker.getTypeArguments(type) : [];
    return !!held?.isUnionType() && held.getTypes().some((member: any) => checker.typeToString(member) === "undefined");
  }

  private isHostValue(node: Node): boolean {
    node = this.unparen(node);
    if (this.is(node, "NewExpression")) return this.env.classes.has(this.text(node.expression));
    if (this.is(node, "CallExpression") && this.is(node.expression, "PropertyAccessExpression")) return this.isHost(node.expression.expression);
    if (this.is(node, "NonNullExpression")) return this.isHostValue(node.expression);
    return false;
  }

  private isHost(node: Node): boolean {
    node = this.unparen(node);
    return this.is(node, "Identifier") && this.hosts.has(node.text);
  }

  private number(text: string): string {
    let out = text.replace(/_/g, "");
    if (out.startsWith(".")) out = "0" + out;
    if (out.endsWith(".")) out += "0";
    if (this.floats && /^\d+$/.test(out)) out += ".0";
    return out;
  }

  private withFloats<T>(on: boolean, run: () => T): T {
    const before = this.floats;
    this.floats = on;
    try { return run(); } finally { this.floats = before; }
  }

  expr(node: Node, mode: "markup" | "code"): string {
    const K = this.is.bind(this);
    if (K(node, "JsxElement", "JsxSelfClosingElement", "JsxFragment")) return this.markup(node);
    if (K(node, "ParenthesizedExpression")) {
      const inner = this.unparen(node);
      if (K(inner, "JsxElement", "JsxSelfClosingElement", "JsxFragment", "ArrowFunction")) return this.expr(inner, mode);
      return `(${this.expr(node.expression, mode)})`;
    }
    if (K(node, "StringLiteral", "NoSubstitutionTemplateLiteral")) return rustString(node.text);
    if (K(node, "TemplateExpression")) {
      let format = node.head.text.replace(/[{}]/g, (c: string) => c + c);
      const args: string[] = [];
      for (const span of node.templateSpans) {
        format += "{}" + span.literal.text.replace(/[{}]/g, (c: string) => c + c);
        args.push(this.expr(span.expression, "code"));
      }
      return `format!(${rustString(format)}, ${args.join(", ")})`;
    }
    if (K(node, "NumericLiteral")) return this.number(this.text(node));
    if (K(node, "TrueKeyword")) return "true";
    if (K(node, "FalseKeyword")) return "false";
    if (K(node, "NullKeyword")) return "None";
    if (K(node, "Identifier")) return node.text === "undefined" ? "None" : node.text;
    if (K(node, "AsExpression", "NonNullExpression", "SatisfiesExpression")) return this.expr(node.expression, mode);
    if (K(node, "ArrayLiteralExpression")) {
      const items = node.elements.map((item: Node) => {
        if (K(item, "SpreadElement")) this.fail(item, "spread has no mechanical Rust form");
        return this.expr(item, mode);
      });
      return `[${items.join(", ")}]`;
    }
    if (K(node, "ObjectLiteralExpression")) {
      if (mode === "code" && this.floats) this.fail(node, "an object literal passed to a core class method has no mechanical Rust form");
      const items = node.properties.map((prop: Node) => {
        if (K(prop, "PropertyAssignment")) {
          if (K(prop.name, "ComputedPropertyName")) this.fail(prop, "computed keys have no view! form");
          const key = K(prop.name, "StringLiteral") ? rustString(prop.name.text) : this.text(prop.name);
          return `${key}: ${this.expr(prop.initializer, mode)}`;
        }
        if (K(prop, "ShorthandPropertyAssignment")) return this.text(prop.name);
        this.fail(prop, "object member without a view! form");
      });
      return items.length ? `{ ${items.join(", ")} }` : "{}";
    }
    if (K(node, "ArrowFunction")) return this.closure(node);
    if (K(node, "ConditionalExpression")) {
      this.requireBoolean(node.condition, "a condition");
      if (mode === "markup") {
        // `view!` makes the arms one type where one is markup (an element or a fragment is a
        // `Node`, and the other arm becomes one): written as TSX writes it. Arms of two other
        // kinds of view (a `&str` and a `String`) are each made a node, as a Rust author makes the
        // two branches of an `if` one type.
        const [whenTrue, whenFalse] = [this.expr(node.whenTrue, mode), this.expr(node.whenFalse, mode)];
        const [kindTrue, kindFalse] = [this.childKind(node.whenTrue), this.childKind(node.whenFalse)];
        const plain = kindTrue === kindFalse || kindTrue === "markup" || kindFalse === "markup";
        const arm = (text: string) => plain ? text : `View::into_node(${text})`;
        return `${this.expr(node.condition, mode)} ? ${arm(whenTrue)} : ${arm(whenFalse)}`;
      }
      return `if ${this.expr(node.condition, mode)} { ${this.expr(node.whenTrue, mode)} } else { ${this.expr(node.whenFalse, mode)} }`;
    }
    if (K(node, "PrefixUnaryExpression", "PostfixUnaryExpression")) return this.unary(node, mode);
    if (K(node, "BinaryExpression")) return this.binary(node, mode);
    if (K(node, "PropertyAccessExpression")) return this.property(node, mode);
    if (K(node, "ElementAccessExpression")) return `${this.expr(node.expression, mode)}[${this.expr(node.argumentExpression, mode)}]`;
    if (K(node, "NewExpression")) {
      const callee = this.text(node.expression);
      const args = (node.arguments ?? []).map((arg: Node) => this.withFloats(this.env.classes.has(callee), () => this.argument(arg, mode)));
      if (callee === "Path2D" && args.length === 1 && this.isString(node.arguments[0])) return `Path2D::from_svg(${args[0]})`;
      return `${callee}::new(${args.join(", ")})`;
    }
    if (K(node, "CallExpression")) return this.call(node, mode);
    this.fail(node, "expression without a mechanical Rust form");
  }

  private argument(arg: Node, mode: "markup" | "code"): string {
    if (this.floats && this.is(this.unparen(arg), "ArrayLiteralExpression")) return "&" + this.expr(arg, mode);
    if (this.env.classes.has(this.typeName(arg))) return "&" + this.expr(arg, mode);
    return this.expr(arg, mode);
  }

  private typeName(node: Node): string {
    const type = this.env.checker.getTypeAtLocation(node);
    return type ? this.env.checker.typeToString(type) : "";
  }

  private unary(node: Node, mode: "markup" | "code"): string {
    const source = this.env.source;
    const operand = node.operand;
    const prefix = this.is(node, "PrefixUnaryExpression");
    const op = prefix ? source.text.slice(node.getStart(source), operand.getStart(source)).trim() : source.text.slice(operand.end, node.end).trim();
    if (op === "++" || op === "--") {
      const target = this.signalTarget(operand);
      if (target) return `${target}.update(|v| *v ${op === "++" ? "+=" : "-="} 1)`;
      return `${this.expr(operand, "code")} ${op === "++" ? "+=" : "-="} 1`;
    }
    return `${op}${this.expr(operand, mode)}`;
  }

  /** JavaScript tests truthiness, Rust a `bool`: a condition must be one on both sides. */
  private requireBoolean(node: Node, what: string): void {
    const type = this.env.checker.getTypeAtLocation(node);
    const shown = type ? this.env.checker.typeToString(type) : "unknown";
    if (!/^(boolean|true|false)$/.test(shown)) this.fail(node, `${what} is ${shown}, not a boolean (write the comparison out)`);
  }

  /** `s` for `s.value` with `s` a signal of the setup. */
  private signalTarget(node: Node): string | undefined {
    node = this.unparen(node);
    if (this.is(node, "PropertyAccessExpression") && this.text(node.name) === "value" && this.is(node.expression, "Identifier") && this.signals.has(node.expression.text)) return node.expression.text;
    return undefined;
  }

  private binary(node: Node, mode: "markup" | "code"): string {
    const op = this.text(node.operatorToken);
    if (op === "=" || /^[-+*/%]=$/.test(op)) {
      const target = this.signalTarget(node.left);
      const right = this.expr(node.right, "code");
      if (target) return op === "=" ? `${target}.set(${right})` : `${target}.update(|v| *v ${op} ${right})`;
      const left = this.unparen(node.left);
      if (op === "=" && this.is(left, "PropertyAccessExpression") && this.isHost(left.expression)) {
        return `${this.expr(left.expression, "code")}.set_${snake(this.text(left.name))}(${this.withFloats(true, () => this.expr(node.right, "code"))})`;
      }
      return `${this.expr(node.left, "code")} ${op} ${right}`;
    }
    if (op === "+" && this.isString(node)) {
      // String concatenation: `"row-" + item` is `format!("row-{}", item)`.
      let format = "";
      const args: string[] = [];
      for (const part of this.concatenated(node)) {
        const inner = this.unparen(part);
        if (this.is(inner, "StringLiteral", "NoSubstitutionTemplateLiteral")) format += inner.text.replace(/[{}]/g, (c: string) => c + c);
        else { format += "{}"; args.push(this.expr(part, "code")); }
      }
      return `format!(${rustString(format)}${args.map(arg => ", " + arg).join("")})`;
    }
    const mapped = op === "===" ? "==" : op === "!==" ? "!=" : op;
    if (op === "??" || op === "instanceof" || op === "in" || op === ",") this.fail(node, `\`${op}\` has no mechanical Rust form`);
    if (op === "&&" || op === "||") { this.requireBoolean(node.left, `the left of ${op}`); if (op === "||") this.requireBoolean(node.right, "the right of ||"); }
    if (op === "/") {
      // JS divides numbers as floats (`16 / 9` is 1.77…, Rust's integer division 1): number
      // literals written as f64, any other operand cast to it.
      const float = (side: Node) => {
        const inner = this.unparen(side);
        const literal = this.is(inner, "NumericLiteral") || (this.is(inner, "PrefixUnaryExpression") && this.is(this.unparen(inner.operand), "NumericLiteral"));
        return literal ? this.withFloats(true, () => this.expr(side, mode)) : `(${this.expr(side, mode)}) as f64`;
      };
      return `${float(node.left)} / ${float(node.right)}`;
    }
    return `${this.expr(node.left, mode)} ${mapped} ${this.expr(node.right, mode)}`;
  }

  private property(node: Node, mode: "markup" | "code"): string {
    const name = this.text(node.name);
    const target = this.signalTarget(node);
    if (target) return `${target}.get()`;
    const object = this.text(node.expression);
    if (object === "Math" && name === "PI") return "std::f64::consts::PI";
    if (name === "length") return `${this.expr(node.expression, mode)}.len()`;
    if (this.isHost(node.expression)) return `${this.expr(node.expression, mode)}.${snake(name)}()`;
    if (this.movesParamField(node)) return `${this.expr(node.expression, mode)}.${name}.clone()`;
    return `${this.expr(node.expression, mode)}.${name}`;
  }

  /** `row.name` read as a value (not `row.name.length`, a call's callee or an index's object) off a closure parameter, a string. */
  private movesParamField(node: Node): boolean {
    if (!this.is(node.expression, "Identifier") || !this.params.has(node.expression.text) || !this.isString(node)) return false;
    const parent = node.parent;
    return !(this.is(parent, "PropertyAccessExpression", "ElementAccessExpression") && parent.expression === node) && !(this.is(parent, "CallExpression") && parent.expression === node);
  }

  private call(node: Node, mode: "markup" | "code"): string {
    const callee = node.expression;
    const args: Node[] = [...node.arguments];
    if (this.is(callee, "Identifier")) {
      const name = callee.text;
      if (name === "computed" && args.length === 1 && this.is(args[0], "ArrowFunction") && !args[0].parameters.length) {
        return `move || ${this.body(args[0].body, mode)}`;
      }
      if (name === "String" && args.length === 1) return `${this.expr(args[0], mode)}.to_string()`;
      const rust = this.env.functions.has(name) ? snake(name) : name;
      return `${rust}(${args.map(arg => this.expr(arg, mode)).join(", ")})`;
    }
    if (this.is(callee, "PropertyAccessExpression")) {
      const method = this.text(callee.name);
      const object = callee.expression;
      if (this.text(object) === "Array" && method === "from" && args.length === 2 && this.is(args[0], "ObjectLiteralExpression")) {
        const length = args[0].properties.find((p: Node) => this.text(p.name) === "length");
        const fn = args[1];
        if (!length || !this.is(fn, "ArrowFunction") || fn.parameters.length !== 2) this.fail(node, "Array.from takes { length } and (_, i) => …");
        return `(0..${this.expr(length.initializer, "code")}).map(${this.closure(fn, [fn.parameters[1]])})`;
      }
      if (method === "map" && args.length === 1 && this.is(args[0], "ArrowFunction")) {
        if (args[0].parameters.length !== 1) this.fail(node, "map's callback takes the item only");
        return `${this.expr(object, mode)}.iter().map(${this.closure(args[0], [...args[0].parameters], false)})`;
      }
      if (this.isHost(object)) {
        const list = this.withFloats(true, () => args.map(arg => this.argument(arg, "code")));
        return `${this.expr(object, "code")}.${this.hostCall(method, args, list)}`;
      }
      return `${this.expr(object, mode)}.${snake(method)}(${args.map(arg => this.expr(arg, mode)).join(", ")})`;
    }
    this.fail(node, "call without a mechanical Rust form");
  }

  /**
   * A core class's method as Rust names it: one method per TypeScript overload, with the arguments
   * TypeScript leaves out written (`fill(path)` -> `fill_path(&path, "nonzero")`, `fill("evenodd")` ->
   * `fill_with("evenodd")`, five-argument `drawImage` -> `draw_image_scaled`, `fillText(t, x, y)` ->
   * `fill_text(t, x, y, None)`), and the `Result` of one that throws in TypeScript unwrapped.
   */
  private hostCall(method: string, args: Node[], list: string[]): string {
    const named = (name: string, ...more: string[]) => `${name}(${[...list, ...more].join(", ")})`;
    if (method === "fill" || method === "clip") {
      if (args.length && this.typeName(args[0]) === "Path2D") return named(`${method}_path`, ...(args.length === 1 ? ['"nonzero"'] : []));
      return named(args.length ? `${method}_with` : method);
    }
    if (method === "drawImage" && args.length === 5) return named("draw_image_scaled");
    if ((method === "fillText" || method === "strokeText") && args.length === 3) return named(snake(method), "None");
    if (THROWING_HOST_METHODS.has(method)) return `${named(snake(method))}.unwrap()`;
    return named(snake(method));
  }

  /** The number of parameters the arrow's contextual type takes, when it has one; `lentParams`: those its declaration types by a type parameter (`item: T`), which Rust lends by reference. */
  private arity(arrow: Node): { count: number; hostParams: Set<number>; lentParams: Set<number> } | undefined {
    const { checker, api } = this.env;
    const contextual = checker.getContextualType(arrow);
    if (!contextual) return undefined;
    const type = checker.getNonNullableType(contextual) ?? contextual;
    const members = type.isUnionType() ? type.getTypes() ?? [] : [type];
    const attribute = this.is(arrow.parent, "JsxExpression") && this.is(arrow.parent.parent, "JsxAttribute") ? this.text(arrow.parent.parent.name) : undefined;
    let count = (attribute !== undefined ? this.env.sharedHandlers?.get(attribute) : undefined) ?? -1;
    const hostParams = new Set<number>();
    const lentParams = new Set<number>();
    for (const member of members) {
      for (const signature of checker.getSignaturesOfType(member, api.SignatureKind.Call)) {
        const params = signature.getParameters();
        count = Math.max(count, params.length);
        const declared = signature.getTarget() ?? signature;
        params.forEach((_: unknown, index: number) => {
          const paramType = checker.getParameterType(signature, index);
          const shown = paramType ? checker.typeToString(paramType) : "";
          if (this.env.classes.has(shown)) hostParams.add(index);
          if (checker.getParameterType(declared, index)?.isTypeParameter()) lentParams.add(index);
        });
      }
    }
    return count < 0 ? undefined : { count, hostParams, lentParams };
  }

  /** `pad`: the closure takes as many parameters as the prop's type passes (Rust closures cannot ignore trailing ones). */
  closure(arrow: Node, params: Node[] = [...arrow.parameters], pad = params.length === arrow.parameters.length): string {
    const names = params.map((param: Node) => {
      if (!this.is(param.name, "Identifier")) this.fail(param, "destructured parameters have no mechanical Rust form");
      if (param.dotDotDotToken) this.fail(param, "rest parameters have no mechanical Rust form");
      return param.name.text as string;
    });
    const context = pad ? this.arity(arrow) : undefined;
    if (context) while (names.length < context.count) names.push("_");
    const hosts = new Set(this.hosts);
    const before = this.hosts;
    if (context) for (const index of context.hostParams) if (names[index] && names[index] !== "_") hosts.add(names[index]!);
    this.hosts = hosts;
    const paramsBefore = this.params;
    this.params = new Set([...paramsBefore, ...names.filter(name => name !== "_")]);
    try {
      const inner = this.unparen(arrow.body);
      const lent = context && this.is(inner, "Identifier") && [...context.lentParams].some(index => names[index] === inner.text);
      // `Clone::clone(item)` is `T` for any lent `&T`; `item.clone()` of a `&&str` warns (rustc's suspicious_double_ref_op).
      return `move |${names.join(", ")}| ${lent ? `Clone::clone(${this.expr(inner, "code")})` : this.body(arrow.body, "code")}`;
    } finally {
      this.hosts = before;
      this.params = paramsBefore;
    }
  }

  /** An arrow's body: code, or markup when it renders (`item => <Text>{item}</Text>`). */
  private body(body: Node, mode: "markup" | "code"): string {
    if (this.is(body, "Block")) return this.block(body);
    const inner = this.unparen(body);
    if (this.is(inner, "JsxElement", "JsxSelfClosingElement", "JsxFragment")) return this.markup(inner);
    return this.expr(body, this.containsJsx(inner) ? "markup" : mode === "markup" ? "code" : mode);
  }

  private containsJsx(node: Node): boolean {
    if (this.is(node, "JsxElement", "JsxSelfClosingElement", "JsxFragment")) return true;
    if (this.is(node, "ArrowFunction")) return false;
    let found = false;
    node.forEachChild((child: Node) => { if (!found && this.containsJsx(child)) found = true; });
    return found;
  }
}
