//! `view!`, `#[component]` and `#[derive(Props)]`.
//!
//! Built on `proc_macro` alone (no `syn`, `quote` or `proc-macro2`): markup is expanded in one
//! walk over the tokens and Rust expressions inside it are scanned, never parsed. `tarve-style`
//! parses `style="..."` and class strings and builds literal styles at compile time.

mod css;
mod expr;
mod hot;
#[cfg(feature = "hot")]
mod hot_diff;
mod object;
mod props;
mod statics;
mod style;
mod text;
mod tokens;
mod unions;
mod view;

use proc_macro::{Delimiter, Literal, TokenStream, TokenTree};

/// TSX markup as a Rust expression.
///
/// ```ignore
/// view! {
///     <div style="padding: 20px">
///         <Text>{move || count.get()}</Text>
///         <Button onClick={move |_| count.update(|v| *v += 1)}>"Incrementar"</Button>
///     </div>
/// }
/// ```
///
/// Every element, intrinsic (`div`, `svg:rect`; a name tarve has no element for, as a custom
/// element `my-el`, is a compile error, as in TSX) or component (`Menu.Item`, `menu::Item`,
/// `List<Item>`), becomes
/// `::tarve::__private::create!(path, |p| p.attr(value)...)` (through a block-local
/// `use ::tarve::__private as __tarve_p;`, which halves each path). Attributes keep their TSX
/// spelling, `-` and `:` becoming `_` and keywords raw identifiers; `{...props}` is
/// `.spread(props)` and a bare attribute `.name(true)`. Children go to `.children((a, b))` on
/// elements and `.children(move || (a, b))` on components (a lone `{|item| ...}` closure child is
/// passed as is). Text follows TSX's whitespace rules and HTML entities; `"literal"` children are
/// text too. `{expr}` children are Rust expressions in which markup may appear wherever an
/// expression can, along with `cond && <A/>` and `cond ? <A/> : <B/>`; a child `cond && x` (or a
/// closure of no parameters giving one) is `x` or nothing whatever `x` is, as TSX renders it.
/// Markup an attribute's value gives in any form (`<A/>`, `(<A/>)`, `c ? <A/> : <B/>`,
/// `c && <A/>`) is built where the prop places it, again for each place. A child `c ? a : b` whose
/// arms differ in type, as TSX allows, shows either: literals at compile time as the text they
/// show (`{c ? "yes" : 0}`), else through `Either`. `vec![..]` holds markup as any expression does.
///
/// Text is read as Rust tokens, so three things in it never reach `view!`: `//` starts a Rust
/// comment, taking the rest of the line (a URL loses all after `https:`), and a `'` that starts no
/// lifetime or char (`'quoted'`, `rock 'n' roll`) and a `\` are errors of rustc's lexer. Write
/// such text as a string: `{"https://tarve.dev"}`, `"rock 'n' roll"`, `{"a\\b"}`. Text ending a
/// line in a URL's scheme (`https:`, what a comment leaves of a URL) is an error saying so. An
/// attribute's single-quoted value of one character (`title='a'`) is the string it is in TSX;
/// longer ones (`'ab'`) rustc's lexer refuses: write them in double quotes.
///
/// Markup of any shape is a `Node`: an element, a fragment (`<>..</>`, `child!((a, b))`) and a
/// view of several roots alike, so the arms of an `if` or a `match`, a closure's branches and
/// separate `view!` calls agree in type as they do in TSX. `<Fragment key={id}>..</Fragment>` is a
/// fragment with a key (tarve's `Fragment`), as in TSX.
///
/// A `style` whose values are all literals (`style="padding: 20px"`, `style={{ padding: 20 }}`,
/// `style={{ color: "red" }}`, `style={"padding: 20px"}`) is built at compile time into statics,
/// shared by equal styles of the view, and so are the literals between a style object's spreads;
/// `class={"p-4"}` is `class="p-4"`. Class strings whose
/// classes are all known compile too, folded under a static `style` as TSX's `styleWithClassName`
/// folds them. In a style object, an object or array under a key that is not a state or a variant
/// (`padding: { top: 20 }`, `radius: { topLeft: 9 }`, `boxShadow: [..]`) is the key's value, typed
/// at compile time when all literal, else `::tarve::__private::style_value!({ "top": t })`. A
/// literal its key does not take (`padding: "abc"`, `width: "20px"`, `display: "inline"`) is a
/// compile error on the value, as `style="..."` refuses one: CSS text where native reads it as
/// such (colours, gradients, shadows, track lists), else the key's own forms (px as a number,
/// `"50%"`, `"auto"`, a viewport unit, its keywords).
///
/// An object literal on any other attribute (`glass={{ tint: "#f00a", size: { w: 2 } }}`) is a
/// closure over the prop's options value, typed by the prop:
/// `.__object::<{ __tarve_p::key("glass") }, _>(|o| o.tint("#f00a").__object::<{ key("size") }, _>(|o| o.w(2)))`,
/// so a wrong member or value is a compile error on that member; `...base` is `.spread(base)`. An
/// array holding object literals is `.__list::<{ key(..) }, _>(|l| l.item(|o| ..).value(x).extend(xs))`.
///
/// The props of an app's component go by their types: a literal whose keys are all style keys
/// carries both forms, `style={{ .. }}`'s (a static when all literal) and the options setters, and
/// the prop's type takes one at compile time (`Style`, `BoundStyle` and `StyleProp` take the style,
/// any name); an object literal on a map prop (`Vec<(String, T)>`) holds its keys as data, its
/// values object or array literals too. tarve's own components and the intrinsic elements are read
/// by name instead (their style and map props, from `rust/parity/inventory.json`).
///
/// A string literal outside the union TSX closes a prop on is a compile error at the literal: on an
/// intrinsic element at once, on a tag named as one of tarve's components when the builder is
/// tarve's (its type decides, so an app's component of that name takes any string). Likewise
/// `renderItem={|item| …}` and `{|item, _| …}`, a row of its item alone on tarve's lists, are an
/// app's component's `renderItem` given the closure as written.
///
/// Limit: object literals are read by the component's name, so on an app's component named as one
/// of tarve's (`Card`, `Button`, `Text`) its plain and options props work as usual, but its style
/// props other than `style`, `contentStyle`, `triggerStyle`, `anchorStyle` and `buttonStyle`
/// refuse a style literal, and a map prop's object literal is a compile error (its keys read as
/// members). Writing it by a path from the app's crate (`<crate::ui::Card>`, `<self::Card>`,
/// `<super::Card>`) reads it as an app's component.
///
/// Doc comments (`///`, `/** */`) are comments wherever TSX takes one (among attributes, in
/// braces); in text, where rustc still hands them over as attributes, they are an error saying how
/// to write a comment (`{/* .. */}`) or the text (`{"/// .."}`).
///
/// Markup a region or a list row builds again keeps each part's native nodes and state by the
/// part's place: the `{…}` child it is written in, then where each tag is written there. A part
/// built before the markup that shows it (`let a = on.then(|| field("a")); let b = field("b");`,
/// then `<Row>{a}{b}</Row>`) is told apart by the order it was built in instead: when `a` is left
/// out `b` takes over its nodes and state, and two keyed lists built in `let`s share their keys;
/// write such a part inside its `{…}` (`<Row>{on.then(|| field("a"))}{field("b")}</Row>`) or as a
/// component. Differs from TSX: there a JSX element held in a variable is only a description, told
/// apart by its place in the markup returned.
#[proc_macro]
pub fn view(input: TokenStream) -> TokenStream {
    view::expand(input)
}

/// Turns `fn Name(a: A, #[prop(default = 3)] b: i32, children: Children) -> impl View` into a
/// component used as `<Name a={..}>..</Name>`: it gets a `NameProps` struct with a builder, and
/// takes that struct as its one parameter.
///
/// ```ignore
/// #[component]
/// fn Panel(title: String, children: Children) -> impl View {
///     view! { <Column><Text>{title}</Text>{children}</Column> }
/// }
/// ```
///
/// `{children}` builds the children where it is written, once, as `children.build()` does: among
/// other children, alone, in a conditional (`{open && children}`, `{if open { Some(children) } else
/// { None }}`), in `<>..</>` or `<Fragment>`, or passed on (`<Card>{children}</Card>`). Children
/// shown again each time something changes (in a `{move || ..}` region, or passed to `Show`) are a
/// `ChildrenFn` parameter instead, built by `children.build()` each time.
///
/// `#[prop(into)]` makes the setter take `impl Into<T>` instead of `impl IntoProp<T>`;
/// `#[prop(optional)]` defaults the prop with `Default::default()`, as does an `Option<T>` type;
/// `#[prop(default = value)]` defaults it to `value`. Leaving out a required prop is a compile
/// error naming it.
///
/// Its tag takes `key={id}` as every tag does (`<Panel key={item.id} title={..}>`): built again
/// with the same key in another order (a list, `<For>` rows, a region), it keeps its state and its
/// nodes, and a new key starts it anew. `key` is no prop, as in TSX: a prop named `key` is a
/// compile error. `ref` is a prop like any other (`r#ref: Option<Ref<Handle>>`, given to
/// `expose`), and `{...props}` sets every prop from a `PanelProps`.
#[proc_macro_attribute]
pub fn component(args: TokenStream, item: TokenStream) -> TokenStream {
    props::component(args, item)
}

/// The builder `#[component]` generates, for a hand-written props struct taken as
/// `fn Name(Props { a, children }: Props)`. Fields take the same `#[prop(...)]` options.
#[proc_macro_derive(Props, attributes(prop))]
pub fn derive_props(item: TokenStream) -> TokenStream {
    props::derive(item)
}

/// An app's own type as a prop value: `Prop<T>` then takes a plain `T` as well as a signal or a
/// closure (`impl IntoProp<Prop<T>> for T`).
#[proc_macro_derive(Prop)]
pub fn derive_prop(item: TokenStream) -> TokenStream {
    props::derive_prop(item)
}

/// A struct of options an object literal writes (`glass={{ tint: "red", size: { w: 2 } }}`):
/// `Default` from its field defaults (`#[prop(default = ..)]`, else `Default::default()`; every
/// field is optional, so don't derive `Default` too), a setter per field (`#[prop(into)]` as in
/// `Props`), `spread` for `{ ...base }`, nested object literals for fields whose types are
/// options too, and the plain `Prop` value of `#[derive(Prop)]` (don't derive both).
#[proc_macro_derive(Options, attributes(prop))]
pub fn derive_options(item: TokenStream) -> TokenStream {
    props::derive_options(item)
}

/// Hot reload's comparison of views as built and as saved (`hot::helper`): what `tarve dev`
/// (packages/core/rust-hot.ts) runs rustc on.
#[cfg(feature = "hot")]
#[doc(hidden)]
#[proc_macro]
pub fn __hot(input: TokenStream) -> TokenStream {
    hot::helper(input)
}

/// Expansion as a string literal, for tests: `__expand!(view { .. })`,
/// `__expand!(component { fn .. })`, `__expand!(props { struct .. })`, `__expand!(prop { struct .. })`.
/// `__expand!(time { .. })` expands `view!` 20 times and gives
/// `(fastest_ns, median_ns, output_tokens)`.
#[doc(hidden)]
#[proc_macro]
pub fn __expand(input: TokenStream) -> TokenStream {
    let mut it = input.into_iter();
    let (Some(TokenTree::Ident(kind)), Some(TokenTree::Group(g))) = (it.next(), it.next()) else {
        panic!("expected `kind {{ .. }}`");
    };
    assert_eq!(g.delimiter(), Delimiter::Brace, "expected `kind {{ .. }}`");
    let out = match kind.to_string().as_str() {
        "view" => view::expand(g.stream()),
        "component" => props::component(TokenStream::new(), g.stream()),
        "props" => props::derive(g.stream()),
        "prop" => props::derive_prop(g.stream()),
        "options" => props::derive_options(g.stream()),
        "time" => return time(g.stream()),
        other => panic!("unknown expansion `{other}`"),
    };
    TokenTree::Literal(Literal::string(&out.to_string())).into()
}

fn time(input: TokenStream) -> TokenStream {
    fn count(s: TokenStream) -> usize {
        s.into_iter()
            .map(|tt| {
                if let TokenTree::Group(g) = tt {
                    2 + count(g.stream())
                } else {
                    1
                }
            })
            .sum()
    }
    let mut runs = Vec::with_capacity(20);
    let mut tokens = 0;
    for _ in 0..20 {
        let input = input.clone();
        let start = std::time::Instant::now();
        let out = view::expand(input);
        runs.push(start.elapsed().as_nanos() as u64);
        tokens = count(out);
    }
    runs.sort_unstable();
    let mut items = Vec::new();
    for (k, n) in [runs[0], runs[runs.len() / 2], tokens as u64]
        .into_iter()
        .enumerate()
    {
        if k > 0 {
            tokens::op(&mut items, ",", proc_macro::Span::call_site());
        }
        items.push(Literal::u64_unsuffixed(n).into());
    }
    let mut out = Vec::with_capacity(1);
    tokens::group(
        &mut out,
        Delimiter::Parenthesis,
        items,
        proc_macro::Span::call_site(),
    );
    out.into_iter().collect()
}
