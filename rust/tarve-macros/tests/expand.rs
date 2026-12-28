//! Expansion snapshots. Whitespace outside string literals is ignored, since how
//! `TokenStream`'s `Display` spaces tokens is rustc's business.

use tarve_macros::__expand;

fn squash(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut string, mut escaped) = (false, false);
    for c in s.chars() {
        if string {
            string = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if c == '"' {
            string = true;
        } else if c.is_whitespace() {
            continue;
        }
        out.push(c);
    }
    out
}

/// `s` without the place each `create!` ends with (`, 123u64)`): where the markup is written.
fn unplaced(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("u64)") {
        let before = &rest[..at];
        let digits = before.len() - before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let start = at - digits;
        if digits > 0 && rest[..start].ends_with(',') {
            out.push_str(&rest[..start - 1]);
        } else {
            out.push_str(&rest[..at + 3]);
        }
        rest = &rest[at + 3..];
    }
    out.push_str(rest);
    out
}

#[track_caller]
fn check(actual: &str, expected: &str) {
    assert_eq!(
        unplaced(&squash(actual)),
        squash(expected),
        "\nactual expansion:\n{actual}\n"
    );
}

const P: &str = "use ::tarve::__private as __tarve_p;";
const E: &str = "use ::tarve::elements as __tarve_e;";
const CREATE: &str = "__tarve_p::create!";
const CHILD: &str = "__tarve_p::child!";
const TEXT: &str = "__tarve_p::text!";
const STYLE: &str = "__tarve_p::style!";

#[test]
fn user_example() {
    check(
        __expand!(view { <div style="padding: 20px"><Text>{move || count.get()}</Text><Button onClick={move |_| count.update(|v| *v += 1)}>"Incrementar"</Button></div> }),
        &format!(
            "{{ {P} {E} {S} {} {CREATE}(__tarve_e::div, |p| p.style({}).children((
                {CREATE}(Text, |p| p.children(move || ({CHILD}(move || count.get()),))),
                {CREATE}(Button, |p| p.onClick(move |_| count.update(|v| *v += 1)).children(__tarve_p::text_children(\"Incrementar\")))
            ))) }}",
            data(0, "__tarve_v::Number(20.0),", "__tarve_k::Padding,"),
            from_static(1)
        ),
    );
}

#[test]
fn attributes() {
    check(
        __expand!(view { <Menu.Item aria-label="x" xlink:href="#a" type="t" ref={r} key={k} {...rest} disabled width=20 icon=<Icon/> title={<b/>} /> }),
        &format!(
            "{{ {P} {E} #[allow(unused_imports)] use ::tarve::__private::Keyed as _; {CREATE}(Menu::Item, |p| p.aria_label(\"x\").xlink_href(\"#a\").r#type(\"t\").r#ref(r).key(k).spread(rest)
                .disabled(true).width(20).icon(__tarve_p::Markup(move || {CREATE}(Icon, |p| p)))
                .title(__tarve_p::Markup(move || {CREATE}(__tarve_e::b, |p| p)))) }}"
        ),
    );
    check(
        __expand!(view { <menu::Item self={1} loop/> }),
        &format!("{{ {P} {CREATE}(menu::Item, |p| p.self_(1).r#loop(true)) }}"),
    );
    check(__expand!(view { <></> }), &format!("{{ {P} {CHILD}(()) }}"));
    // Markup in any form an expression gives it is markup as a bare element is: built where the
    // prop places it, again for each place.
    check(
        __expand!(view { <Breadcrumb separator={(<Icon/>)} a={rtl ? <A/> : <B/>} b={c && <A/>}/> }),
        &format!(
            "{{ {P} {CREATE}(Breadcrumb, |p| p.separator(__tarve_p::Markup(move || {CREATE}(Icon, |p| p)))
                .a(__tarve_p::Markup(move || if rtl {{ {CREATE}(A, |p| p) }} else {{ {CREATE}(B, |p| p) }}))
                .b(__tarve_p::Markup(move || {CHILD}(if c {{ ::core::option::Option::Some({CREATE}(A, |p| p)) }}
                    else {{ ::core::option::Option::None }})))) }}"
        ),
    );
}

#[test]
fn generics_and_closure_children() {
    check(
        __expand!(view { <List<Item> items={v}>{|i| <li>{i}</li>}</List> }),
        &format!(
            "{{ {P} {E} {CREATE}(List::<Item>, |p| p.items(v).children(|i| {CREATE}(__tarve_e::li, |p| p.children(({CHILD}(i),))))) }}"
        ),
    );
}

/// The view's use of `RenderItemMember`, for `renderItemAlone`/`renderItemUnread` on an app's
/// component.
const R: &str = "#[allow(unused_imports)] use ::tarve::__private::RenderItemMember as _;";

/// `renderItem` of one parameter is a row of its item alone (`renderItemAlone`), of two whose
/// second is `_` (an index it cannot read) too (`renderItemUnread`, the closure as written, which
/// an app's component takes as its `renderItem`); of two, of its item and index.
#[test]
fn a_render_item_of_one_parameter() {
    check(
        __expand!(view { <List<Item> renderItem={move |i| f(i)} keyForItem={|i, _| k(i)}/> }),
        &format!(
            "{{ {P} {R} {CREATE}(List::<Item>, |p| p.renderItemAlone(move |i| f(i)).keyForItem(|i, _| k(i))) }}"
        ),
    );
    check(
        __expand!(view { <List<Item> renderItem={|i, _| f(i)}/> }),
        &format!("{{ {P} {R} {CREATE}(List::<Item>, |p| p.renderItemUnread(|i, _| f(i))) }}"),
    );
    check(
        __expand!(view { <List<Item> renderItem={move |i: Vec<(u8, u8)>, _: usize| f(i)}/> }),
        &format!(
            "{{ {P} {R} {CREATE}(List::<Item>, |p| p.renderItemUnread(move |i: Vec<(u8, u8)>, _: usize| f(i))) }}"
        ),
    );
    check(
        __expand!(view { <List<Item> renderItem={|i: Vec<(u8, u8)>, n| f(i, n)}/> }),
        &format!(
            "{{ {P} {CREATE}(List::<Item>, |p| p.renderItem(|i: Vec<(u8, u8)>, n| f(i, n))) }}"
        ),
    );
    check(
        __expand!(view { <List<Item> renderItem={|_, _n| f()}/> }),
        &format!("{{ {P} {CREATE}(List::<Item>, |p| p.renderItem(|_, _n| f())) }}"),
    );
}

#[test]
fn idioms() {
    check(
        __expand!(view { <>{ok && <A/>}{a ? <B/> : <C/>}{/* c */}{}</> }),
        &format!(
            "{{ {P} {CHILD}(({CHILD}(if ok {{ ::core::option::Option::Some({CREATE}(A, |p| p)) }} else {{ ::core::option::Option::None }}),
              {CHILD}(if a {{ {CREATE}(B, |p| p) }} else {{ {CREATE}(C, |p| p) }}))) }}"
        ),
    );
    check(
        __expand!(view { <>{x.map(|v| v > 1 ? <A/> : <B/>)}{r?}{<T as Tr>::f() < g}</> }),
        &format!(
            "{{ {P} {CHILD}(({CHILD}(x.map(|v| if v > 1 {{ {CREATE}(A, |p| p) }} else {{ {CREATE}(B, |p| p) }})), {CHILD}(r?), {CHILD}(<T as Tr>::f() < g))) }}"
        ),
    );
    // A child `c && x` is `x` or nothing whatever `x` is (and so a closure's of no parameters);
    // elsewhere, and in a closure of parameters, `&&` is Rust's.
    check(
        __expand!(view { <>{show && "Loading"}{a && b && n + 1}{move || on.get() && "on"}{|x| a && x}{f(a && b)}</> }),
        &format!(
            "{{ {P} {CHILD}(({CHILD}(if show {{ ::core::option::Option::Some(\"Loading\") }} else {{ ::core::option::Option::None }}),
              {CHILD}(if a && b {{ ::core::option::Option::Some(n + 1) }} else {{ ::core::option::Option::None }}),
              {CHILD}(move || if on.get() {{ ::core::option::Option::Some(\"on\") }} else {{ ::core::option::Option::None }}),
              {CHILD}(|x| a && x), {CHILD}(f(a && b)))) }}"
        ),
    );
    // Doc comments are comments, among attributes and in braces.
    check(
        __expand!(view { <p /** note */ id="a" /// line
            >{/** note */}{/** note */ x}</p> }),
        &format!("{{ {P} {E} {CREATE}(__tarve_e::p, |p| p.id(\"a\").children(({CHILD}(x),))) }}"),
    );
    // An arm beside markup is a child of any kind; arms of markup or none stay as written.
    check(
        __expand!(view { <A>{a ? <B/> : "b"}{a ? s : b ? <C/> : <D/>}{a ? s : t}</A> }),
        &format!(
            "{{ {P} {CREATE}(A, |p| p.children(move || ({CHILD}(if a {{ {CREATE}(B, |p| p) }} else {{ {CHILD}(\"b\") }}),
              {CHILD}(if a {{ {CHILD}(s) }} else {{ if b {{ {CREATE}(C, |p| p) }} else {{ {CREATE}(D, |p| p) }} }}),
              {CHILD}(if a {{ s }} else {{ t }})))) }}"
        ),
    );
    // A child's arms of two types, as TSX takes either: literals other than `bool` the text their
    // `View` shows, at compile time; a literal beside anything else, or a `bool`, `Either`'s arm.
    check(
        __expand!(view { <A>{c ? "yes" : 0}{c ? -1.50 : 'x'}{c ? 1 : 2}{c ? "a" : false}{a ? s : "t"}{x.map(|v| v ? 1 : "n")}</A> }),
        &format!(
            "{{ {P} {CREATE}(A, |p| p.children(move || ({CHILD}(if c {{ \"yes\" }} else {{ \"0\" }}),
              {CHILD}(if c {{ \"-1.5\" }} else {{ \"x\" }}), {CHILD}(if c {{ 1 }} else {{ 2 }}),
              {CHILD}(if c {{ __tarve_p::Either::A(\"a\") }} else {{ __tarve_p::Either::B(false) }}),
              {CHILD}(if a {{ __tarve_p::Either::A(s) }} else {{ __tarve_p::Either::B(\"t\") }}),
              {CHILD}(x.map(|v| if v {{ 1 }} else {{ \"n\" }}))))) }}"
        ),
    );
    // Markup in `vec![..]` is markup.
    check(
        __expand!(view { <p>{vec![<A/>, <B/>]}{vec![x; 3]}</p> }),
        &format!(
            "{{ {P} {E} {CREATE}(__tarve_e::p, |p| p.children(({CHILD}(vec![{CREATE}(A, |p| p), {CREATE}(B, |p| p)]), {CHILD}(vec![x; 3])))) }}"
        ),
    );
}

/// Constants are built at compile time as their plain forms are: an alias's literal (`color`),
/// `{"..."}` for `"..."`, a single-quoted character for its string.
#[test]
fn constants_as_their_plain_forms() {
    let aliased = __expand!(view { <div style={{ color: "red", padding: 4 }}/> });
    assert!(
        !squash(aliased).contains("style!") && squash(aliased).contains("__tarve_k::Foreground"),
        "{aliased}"
    );
    let plain = |s: &str| unplaced(&squash(s));
    assert_eq!(
        plain(
            __expand!(view { <div class={"p-4"} className="flex" style={"padding: 2px"} title='a'/> })
        ),
        plain(
            __expand!(view { <div class="p-4" className="flex" style="padding: 2px" title="a"/> })
        ),
    );
}

#[test]
fn text() {
    check(
        __expand!(view { <p>
            Tom &amp;
            Jerry</p> }),
        &format!(
            "{{ {P} {E} {CREATE}(__tarve_e::p, |p| p.children(({TEXT}(\"Tom & Jerry\"),))) }}"
        ),
    );
    check(
        __expand!(view { <p>"a" "b"</p> }),
        &format!(
            "{{ {P} {E} {CREATE}(__tarve_e::p, |p| p.children(({TEXT}(\"a\"), {TEXT}(\"b\")))) }}"
        ),
    );
}

const S: &str = "use ::tarve::__private::tarve_style as __tarve_s; \
    use ::tarve::__private::tarve_style::StyleValue as __tarve_v; \
    use ::tarve::__private::tarve_style::StyleKey as __tarve_k;";

/// The statics of a style of `values` under `keys`, its data the last static `__S{last}`.
fn data(n: usize, values: &str, keys: &str) -> String {
    format!(
        "static __S{n}: [__tarve_v; {count}] = [{values}]; \
         static __S{m}: __tarve_s::StyleData = __tarve_s::StyleData::new(&[{keys}], &__S{n});",
        count = values.matches("),").count(),
        m = n + 1,
    )
}

fn from_static(n: usize) -> String {
    format!("__tarve_s::Style::from_static(&__S{n})")
}

#[test]
fn styles() {
    let padding = data(0, "__tarve_v::Number(20.0),", "__tarve_k::Padding,");
    check(
        __expand!(view { <div style={{ padding: 20 }}/> }),
        &format!(
            "{{ {P} {E} {S} {padding} {CREATE}(__tarve_e::div, |p| p.style({})) }}",
            from_static(1)
        ),
    );
    // Equal styles in one view share their statics.
    check(
        __expand!(view { <><div style={{ padding: 20 }}/><p style="padding: 20px"/></> }),
        &format!(
            "{{ {P} {E} {S} {padding} {CHILD}(({CREATE}(__tarve_e::div, |p| p.style({0})),
                {CREATE}(__tarve_e::p, |p| p.style({0})))) }}",
            from_static(1)
        ),
    );
    let hover = data(0, "__tarve_v::Number(0.5),", "__tarve_k::Opacity,");
    let outer = data(
        2,
        &format!(
            "__tarve_v::Number(20.0), __tarve_v::Number(12.0), __tarve_v::Style({}),",
            from_static(1)
        ),
        "__tarve_k::Padding, __tarve_k::FontSize, __tarve_k::Hover,",
    );
    check(
        __expand!(view { <div style={{ padding: 20, "font-size": 12, hover: { opacity: 0.5 }, ...base }}/> }),
        &format!(
            "{{ {P} {E} {S} {hover} {outer} {CREATE}(__tarve_e::div, |p| p.style({STYLE}{{ ..{}, ..base, }})) }}",
            from_static(3)
        ),
    );
}

#[test]
fn host_keys() {
    check(
        __expand!(view { <div style={{ objectFit: "cover", padding: 2 }}/> }),
        &format!(
            "{{ {P} {E} {S}
                static __S0: [__tarve_v; 2] = [__tarve_v::Number(2.0),
                    __tarve_v::Str(__tarve_s::Text::from_static(&::std::borrow::Cow::Borrowed(\"cover\"))),];
                static __S1: __tarve_s::StyleData = __tarve_s::StyleData::with_host(
                    &[__tarve_k::Padding,], &[__tarve_s::HostKey::ObjectFit,], &__S0);
                {CREATE}(__tarve_e::div, |p| p.style({})) }}",
            from_static(1)
        ),
    );
}

#[test]
fn mixed_styles() {
    let xl2 = data(0, "__tarve_v::Number(24.0),", "__tarve_k::FontSize,");
    let outer = data(
        2,
        &format!(
            "__tarve_v::Number(20.0), __tarve_v::Style({}),",
            from_static(1)
        ),
        "__tarve_k::Padding, __tarve_k::Xl2,",
    );
    check(
        __expand!(view { <div style={{ width: w, padding: 20, hover: { opacity: x }, "2xl": { fontSize: 24 } }}/> }),
        &format!(
            "{{ {P} {E} {S} {xl2} {outer} {CREATE}(__tarve_e::div, |p| p.style({STYLE}{{
                ..{}, width: w, hover: {{ opacity: x, }},
            }})) }}",
            from_static(3)
        ),
    );
    // The literals between two spreads are static each; an alias after a spread is `style!`'s, as
    // what the spread holds decides it.
    check(
        __expand!(view { <div style={{ padding: 1, ...base, margin: 2, color: "red" }}/> }),
        &format!(
            "{{ {P} {E} {S} {} {} {CREATE}(__tarve_e::div, |p| p.style({STYLE}{{ ..{}, ..base, ..{}, color: \"red\", }})) }}",
            data(0, "__tarve_v::Number(1.0),", "__tarve_k::Padding,"),
            data(2, "__tarve_v::Number(2.0),", "__tarve_k::Margin,"),
            from_static(1),
            from_static(3)
        ),
    );
    // A literal sharing its key with an entry `style!` reads stays where it is written.
    check(
        __expand!(view { <div style={{ ...base, padding: 1, padding: n }}/> }),
        &format!(
            "{{ {P} {E} {CREATE}(__tarve_e::div, |p| p.style({STYLE}{{ ..base, padding: 1, padding: n, }})) }}"
        ),
    );
    check(
        __expand!(view { <div style={{ "2xl": { fontSize: n }, padding: 3, ...base }}/> }),
        &format!(
            "{{ {P} {E} {S} {} {CREATE}(__tarve_e::div, |p| p.style({STYLE}{{ ..{}, _2xl: {{ fontSize: n, }}, ..base, }})) }}",
            data(0, "__tarve_v::Number(3.0),", "__tarve_k::Padding,"),
            from_static(1)
        ),
    );
}

#[test]
fn derive_prop() {
    check(
        __expand!(prop { pub struct Filter<'a, T: Clone>(&'a T) where T: Copy; }),
        "impl<'a, T: Clone,> ::tarve::__private::IntoProp<::tarve::__private::Prop<Filter<'a, T,>,>,>
            for Filter<'a, T,> where T: Copy {
            #[inline] fn into_prop(self) -> ::tarve::__private::Prop<Filter<'a, T,>,> {
                ::tarve::__private::Prop::Static(self) } }
        impl<'a, T: Clone,> ::tarve::__private::StandIn for Filter<'a, T,>
            where for<'__s> Filter<'a, T,>: ::core::default::Default, T: Copy {
            #[inline] fn stand_in() -> Self { ::core::default::Default::default() } }",
    );
    check(
        __expand!(prop { enum Mode { A, B } }),
        "impl ::tarve::__private::IntoProp<::tarve::__private::Prop<Mode,>,> for Mode {
            #[inline] fn into_prop(self) -> ::tarve::__private::Prop<Mode,> {
                ::tarve::__private::Prop::Static(self) } }
        impl ::tarve::__private::StandIn for Mode where for<'__s> Mode: ::core::default::Default {
            #[inline] fn stand_in() -> Self { ::core::default::Default::default() } }",
    );
}

#[test]
fn derive_options() {
    check(
        __expand!(options { pub struct Size { /// Width.
            #[prop(default = 1)] pub w: i32 } }),
        r#"
        impl ::core::default::Default for Size { #[inline] fn default() -> Self { Size { w: { 1 }, } } }
        #[allow(non_snake_case)] impl Size {
            #[doc = " Width."] #[inline] pub fn w(mut self, value: impl ::tarve::__private::IntoProp<i32>) -> Self {
                self.w = ::tarve::__private::IntoProp::into_prop(value); self }
            #[inline] pub fn spread(self, base: Self) -> Self { base }
        }
        impl ::tarve::__private::FromOptions for Size {
            type Options = Self; #[inline] fn from_options(value: Self) -> Self { value } }
        impl ::tarve::__private::Member<{ ::tarve::__private::key("w") }> for Size {
            type Value = i32; type Output = Self; #[inline] fn member(mut self, value: i32) -> Self { self.w = value; self } }
        impl ::tarve::__private::IntoProp<::tarve::__private::Prop<Size,>,> for Size {
            #[inline] fn into_prop(self) -> ::tarve::__private::Prop<Size,> { ::tarve::__private::Prop::Static(self) } }
        impl ::tarve::__private::StandIn for Size where for<'__s> Size: ::core::default::Default {
            #[inline] fn stand_in() -> Self { ::core::default::Default::default() } }
        "#,
    );
}

#[test]
fn object_literals() {
    let o = "__o";
    check(
        __expand!(view { <div glass={{ tint: "#f00a", size: { w: x }, stops: [1, { at: 2 }, ...more], y, ...base }}/> }),
        &format!(
            "{{ {P} {E} use ::tarve::__private::ObjectExt as _;
                {CREATE}(__tarve_e::div, |p| p.__object::<{{ __tarve_p::key(\"glass\") }}, _>(|{o}| {o}
                    .tint(\"#f00a\")
                    .__object::<{{ __tarve_p::key(\"size\") }}, _>(|{o}| {o}.w(x))
                    .__list::<{{ __tarve_p::key(\"stops\") }}, _>(|__l| __l.value(1).item(|{o}| {o}.at(2)).extend(more))
                    .y(y).spread(base))) }}"
        ),
    );
    // An array without object literals goes to the setter: as written, or a `Vec` when spreading.
    check(
        __expand!(view { <div items={[a, ...b]} other={[1, 2]}/> }),
        &format!(
            "{{ {P} {E} {CREATE}(__tarve_e::div, |p| p
                .items({{ let mut __v = ::std::vec::Vec::new(); __v.push(a); __v.extend(b); __v }})
                .other([1, 2])) }}"
        ),
    );
    // Arrays of arrays holding objects; a map's data keys; whole numbers among decimals.
    check(
        __expand!(view { <Scene grid={[[{ w: 1 }], r]} uniforms={{ time: t, "my-key": { w: 1 }, ...m }} n={[0, -1, 1.5]} c={[0, 1]}/> }),
        &format!(
            "{{ {P} use ::tarve::__private::ObjectExt as _;
                {CREATE}(Scene, |p| p
                    .__list::<{{ __tarve_p::key(\"grid\") }}, _>(|__l| __l.list(|__l| __l.item(|{o}| {o}.w(1))).value(r))
                    .__map::<{{ __tarve_p::key(\"uniforms\") }}, _>(|__m| __m.__entry(\"time\", t)
                        .__entry_object(\"my-key\", |{o}| {o}.w(1)).spread(m))
                    .n([0.0, -1.0, 1.5]).c([0, 1])) }}"
        ),
    );
    // An app's component's object literal: its plain members are methods of the view's traits of
    // map keys and, the style keys among them, of style keys.
    check(
        __expand!(view { <Panel p={{ a: 1, opacity: x }}/> }),
        &format!(
            "{{ {P} use ::tarve::__private::ObjectExt as _;
                #[allow(non_camel_case_types, non_snake_case, dead_code)] trait __tarve_map_keys: __tarve_p::MapEntries {{
                    fn a<__V: __tarve_p::IntoProp<<Self as __tarve_p::MapEntries>::Value>>(self, value: __V) -> Self
                        {{ __tarve_p::MapEntries::map_entry(self, \"a\", value) }}
                    fn opacity<__V: __tarve_p::IntoProp<<Self as __tarve_p::MapEntries>::Value>>(self, value: __V) -> Self
                        {{ __tarve_p::MapEntries::map_entry(self, \"opacity\", value) }}
                }} impl<__T> __tarve_map_keys for __tarve_p::ObjectMap<__T> {{}}
                #[allow(non_camel_case_types, non_snake_case, dead_code)] trait __tarve_style_keys: Sized {{
                    fn opacity<__V, __M>(self, value: __V) -> Self where Self: __tarve_p::StyleEntry<__V, __M>
                        {{ __tarve_p::StyleEntry::style_entry(self, \"opacity\", value) }}
                }} impl __tarve_style_keys for __tarve_p::StyleOptions {{}}
                {CREATE}(Panel, |p| p.__member_object::<{{ __tarve_p::key(\"p\") }}, _>(\"p\", |{o}| {o}.a(1).opacity(x))) }}"
        ),
    );
    // A literal of an app's component that is a style: both forms, the prop's type taking one.
    check(
        __expand!(view { <Panel s={{ opacity: x }}/> }),
        &format!(
            "{{ {P} use ::tarve::__private::ObjectExt as _;
                #[allow(non_camel_case_types, non_snake_case, dead_code)] trait __tarve_map_keys: __tarve_p::MapEntries {{
                    fn opacity<__V: __tarve_p::IntoProp<<Self as __tarve_p::MapEntries>::Value>>(self, value: __V) -> Self
                        {{ __tarve_p::MapEntries::map_entry(self, \"opacity\", value) }}
                }} impl<__T> __tarve_map_keys for __tarve_p::ObjectMap<__T> {{}}
                #[allow(non_camel_case_types, non_snake_case, dead_code)] trait __tarve_style_keys: Sized {{
                    fn opacity<__V, __M>(self, value: __V) -> Self where Self: __tarve_p::StyleEntry<__V, __M>
                        {{ __tarve_p::StyleEntry::style_entry(self, \"opacity\", value) }}
                }} impl __tarve_style_keys for __tarve_p::StyleOptions {{}}
                {CREATE}(Panel, |p| p.__style_or_object::<{{ __tarve_p::key(\"s\") }}, _>(\"s\", |__arm| match __arm {{
                    __tarve_p::Arm::Style => __tarve_p::Built::Style(__tarve_p::StyleArg::from({STYLE}{{ opacity: x, }})),
                    __tarve_p::Arm::Options({o}) => __tarve_p::Built::Options({o}.opacity(x))
                }})) }}"
        ),
    );
    // All literal, its style arm is the static `style={{ .. }}` writes: nothing built at run time.
    check(
        __expand!(view { <Panel s={{ opacity: 0.5 }}/> }),
        &format!(
            "{{ {P} {S} use ::tarve::__private::ObjectExt as _; {}
                #[allow(non_camel_case_types, non_snake_case, dead_code)] trait __tarve_map_keys: __tarve_p::MapEntries {{
                    fn opacity<__V: __tarve_p::IntoProp<<Self as __tarve_p::MapEntries>::Value>>(self, value: __V) -> Self
                        {{ __tarve_p::MapEntries::map_entry(self, \"opacity\", value) }}
                }} impl<__T> __tarve_map_keys for __tarve_p::ObjectMap<__T> {{}}
                #[allow(non_camel_case_types, non_snake_case, dead_code)] trait __tarve_style_keys: Sized {{
                    fn opacity<__V, __M>(self, value: __V) -> Self where Self: __tarve_p::StyleEntry<__V, __M>
                        {{ __tarve_p::StyleEntry::style_entry(self, \"opacity\", value) }}
                }} impl __tarve_style_keys for __tarve_p::StyleOptions {{}}
                {CREATE}(Panel, |p| p.__style_or_object::<{{ __tarve_p::key(\"s\") }}, _>(\"s\", |__arm| match __arm {{
                    __tarve_p::Arm::Style => __tarve_p::Built::Style(__tarve_p::StyleArg::from({})),
                    __tarve_p::Arm::Options({o}) => __tarve_p::Built::Options({o}.opacity(0.5))
                }})) }}",
            data(0, "__tarve_v::Number(0.5),", "__tarve_k::Opacity,"),
            from_static(1)
        ),
    );
    // In a `columns` item, a literal `accessor`, or `key` with no `value` or `render`, names a row
    // field.
    check(
        __expand!(view { <Table columns={[{ key: "name", accessor: "name", header: "N" }, { key: "x", value: f, accessor: by }, { ...c, key: "y" }, { key: "z", render: r }]}/> }),
        &format!(
            "{{ {P} use ::tarve::__private::ObjectExt as _;
                {CREATE}(Table, |p| p.__list::<{{ __tarve_p::key(\"columns\") }}, _>(|__l| __l
                    .item(|{o}| {o}.key(__tarve_p::Field::<{{ __tarve_p::key(\"name\") }}>(\"name\"))
                        .accessor(__tarve_p::Field::<{{ __tarve_p::key(\"name\") }}>(\"name\")).header(\"N\"))
                    .item(|{o}| {o}.key(\"x\").value(f).accessor(by))
                    .item(|{o}| {o}.spread(c).key(\"y\"))
                    .item(|{o}| {o}.key(\"z\").render(r)))) }}"
        ),
    );
    check(
        __expand!(view { <div style={{ width: w, padding: { top: t, left: 1 }, boxShadow: [{ x: s }] }}/> }),
        &format!(
            "{{ {P} {E} {CREATE}(__tarve_e::div, |p| p.style({STYLE}{{ width: w,
                padding: __tarve_p::style_value!({{ \"top\": t, \"left\": 1, }}),
                boxShadow: __tarve_p::style_value!([__tarve_p::style_value!({{ \"x\": s, }}),]), }})) }}"
        ),
    );
}

#[test]
fn css_styles() {
    let calc = "static __S0: __tarve_s::Calc = __tarve_s::Calc::Sum(__tarve_s::CalcSum {
        px: -32.0, percent: 100.0, vw: 0.0, vh: 0.0, vmin: 0.0, vmax: 0.0, });";
    let some = |n: f64| format!("::core::option::Option::Some(__tarve_v::Number({n:?}))");
    let sides = format!(
        "static __S1: __tarve_s::Sides = __tarve_s::Sides {{ top: {}, right: {}, bottom: {}, left: {}, }};",
        some(1.0),
        some(2.0),
        some(1.0),
        some(2.0)
    );
    let values = "__tarve_v::Color(__tarve_s::Rgba::new(255, 0, 0, 255)),
        __tarve_v::Calc(__tarve_s::Shared::from_static(&__S0)),
        __tarve_v::Sides(__tarve_s::Shared::from_static(&__S1)),";
    let style = data(
        2,
        values,
        "__tarve_k::Foreground, __tarve_k::Width, __tarve_k::Padding,",
    );
    check(
        __expand!(view { <div style="color: red; padding: 1px 2px; width: calc(100% - 2rem)"/> }),
        &format!(
            "{{ {P} {E} {S} {calc} {sides} {style} {CREATE}(__tarve_e::div, |p| p.style({})) }}",
            from_static(3)
        ),
    );
}

#[test]
fn class_strings() {
    check(
        __expand!(view { <div class="p-2 bg-lead"/> }),
        &format!("{{ {P} {E} {CREATE}(__tarve_e::div, |p| p.class(\"p-2 bg-lead\")) }}"),
    );
    let flex = data(0, "__tarve_v::Keyword(0),", "__tarve_k::Display,");
    check(
        __expand!(view { <div class="flex" style={{ width: w }}/> }),
        &format!(
            "{{ {P} {E} {S} {flex} {CREATE}(__tarve_e::div, |p| p.class({}).style({STYLE}{{ width: w, }})) }}",
            from_static(1)
        ),
    );
    let merged = data(
        0,
        "__tarve_v::Number(2.0), __tarve_v::Keyword(0),",
        "__tarve_k::Padding, __tarve_k::Display,",
    );
    check(
        __expand!(view { <div class="flex" style={{ padding: 2 }}/> }),
        &format!(
            "{{ {P} {E} {S} {merged} {CREATE}(__tarve_e::div, |p| p.style({})) }}",
            from_static(1)
        ),
    );
    check(
        __expand!(view { <div className="flex"/> }),
        &format!(
            "{{ {P} {E} {S} {flex} {CREATE}(__tarve_e::div, |p| p.style({})) }}",
            from_static(1)
        ),
    );
    check(
        __expand!(view { <div class="flex" {...rest}/> }),
        &format!(
            "{{ {P} {E} {S} {flex} {CREATE}(__tarve_e::div, |p| p.class({}).spread(rest)) }}",
            from_static(1)
        ),
    );
}

#[test]
fn many_children_nest() {
    let out = __expand!(view { <div>{1}{2}{3}{4}{5}{6}{7}{8}{9}{10}{11}{12}{13}{14}</div> });
    let children: Vec<String> = (1..=14).map(|i| format!("{CHILD}({i})")).collect();
    check(
        out,
        &format!(
            "{{ {P} {E} {CREATE}(__tarve_e::div, |p| p.children((({}), ({})))) }}",
            children[..12].join(","),
            children[12..].join(",")
        ),
    );
}

#[test]
fn component() {
    check(
        __expand!(component {
            /// Doc.
            fn Counter(label: String, #[prop(default = 3)] step: i32, children: Children) -> impl View { body }
        }),
        r#"
        #[doc = " Props of [`Counter`]."] #[allow(non_snake_case)]
        struct CounterProps { label: String, step: i32, children: Children, }
        #[doc(hidden)] #[allow(non_snake_case, non_camel_case_types)]
        struct CounterPropsBuilder<__S0, __S1,> { label: __S0, step: ::core::option::Option<i32>, children: __S1, }
        #[doc(hidden)] #[allow(non_camel_case_types)]
        #[diagnostic::on_unimplemented(message = "missing required prop `label` for `<Counter>`", label = "`label` is required")]
        trait __CounterProps_label<T> { fn __get(self) -> T; }
        impl<T> __CounterProps_label<T> for (T,) { #[inline] fn __get(self) -> T { self.0 } }
        #[doc(hidden)] #[allow(non_camel_case_types)]
        #[diagnostic::on_unimplemented(message = "missing required prop `children` for `<Counter>`", label = "`children` is required")]
        trait __CounterProps_children<T> { fn __get(self) -> T; }
        impl<T> __CounterProps_children<T> for (T,) { #[inline] fn __get(self) -> T { self.0 } }
        impl ::tarve::__private::Props for CounterProps {
            type Builder = CounterPropsBuilder<(), (),>;
            #[inline] fn builder() -> Self::Builder {
                CounterPropsBuilder { label: (), step: ::core::option::Option::None, children: (), }
            }
        }
        #[allow(non_snake_case)]
        impl<__S0, __S1,> CounterPropsBuilder<__S0, __S1,> {
            #[inline] fn label(self, value: impl ::tarve::__private::IntoProp<String>) -> CounterPropsBuilder<(String,), __S1,> {
                CounterPropsBuilder { label: (::tarve::__private::IntoProp::into_prop(value),), step: self.step, children: self.children, }
            }
            #[inline] fn step(mut self, value: impl ::tarve::__private::IntoProp<i32>) -> Self {
                if ::tarve::__private::IntoProp::is_left_out(&value) { return self; }
                self.step = ::core::option::Option::Some(::tarve::__private::IntoProp::into_prop(value)); self
            }
            #[inline] fn children(self, value: impl ::tarve::__private::IntoProp<Children>) -> CounterPropsBuilder<__S0, (Children,),> {
                CounterPropsBuilder { label: self.label, step: self.step, children: (::tarve::__private::IntoProp::into_prop(value),), }
            }
            #[inline] fn spread(self, props: CounterProps) -> CounterPropsBuilder<(String,), (Children,),> {
                CounterPropsBuilder { label: (props.label,), step: ::core::option::Option::Some(props.step), children: (props.children,), }
            }
        }
        impl<__S0, __S1,> ::tarve::__private::Keyed for CounterPropsBuilder<__S0, __S1,> {}
        impl<__S0, __S1,> ::tarve::__private::Member<{ ::tarve::__private::key("label") }> for CounterPropsBuilder<__S0, __S1,> {
            type Value = String; type Output = CounterPropsBuilder<(String,), __S1,>;
            #[inline] fn member(self, value: String) -> CounterPropsBuilder<(String,), __S1,> { self.label(value) }
        }
        impl<__S0, __S1,> ::tarve::__private::Member<{ ::tarve::__private::key("step") }> for CounterPropsBuilder<__S0, __S1,> {
            type Value = i32; type Output = Self;
            #[inline] fn member(self, value: i32) -> Self { self.step(value) }
        }
        impl<__S0, __S1,> ::tarve::__private::Member<{ ::tarve::__private::key("children") }> for CounterPropsBuilder<__S0, __S1,> {
            type Value = Children; type Output = CounterPropsBuilder<__S0, (Children,),>;
            #[inline] fn member(self, value: Children) -> CounterPropsBuilder<__S0, (Children,),> { self.children(value) }
        }
        impl<__S0: __CounterProps_label<String>, __S1: __CounterProps_children<Children>,> ::tarve::__private::Build for CounterPropsBuilder<__S0, __S1,> {
            type Output = CounterProps;
            #[inline] fn build(self) -> CounterProps {
                CounterProps {
                    label: __CounterProps_label::__get(self.label),
                    step: match self.step { ::core::option::Option::Some(v) => v, ::core::option::Option::None => { 3 }, },
                    children: __CounterProps_children::__get(self.children),
                }
            }
        }
        #[doc = " Doc."] #[allow(non_snake_case)]
        fn Counter(CounterProps { label, step, children, }: CounterProps) -> impl View { body }
        "#,
    );
}
