//! `#[component]` and `#[derive(Props)]`: the props struct, a typestate builder whose setters take
//! `impl IntoProp<T>`, and the `Props`/`Build` impls `create!` uses.

use proc_macro::{Delimiter, Group, Ident, Span, TokenStream, TokenTree};

use crate::tokens::{
    self, Error, Tokens, angle_end, is_ident, is_path_sep, is_punct, split_commas,
};

struct Field {
    docs: Tokens,
    name: Ident,
    ty: Tokens,
    kind: Kind,
    into: bool,
    mutable: bool,
}

enum Kind {
    Required,
    Default(Tokens),
    /// `Default::default()`: `#[prop(optional)]` or an `Option<T>` type.
    DefaultTrait,
}

#[derive(Default)]
struct Opts {
    into: bool,
    optional: bool,
    default: Option<Tokens>,
}

#[derive(Default)]
struct Generics {
    /// Parameters with bounds, without defaults.
    decls: Vec<Tokens>,
    args: Vec<Tokens>,
}

struct Model<'a> {
    /// Who needs the props, in messages: `<Button>` or `ButtonProps`.
    owner: String,
    vis: &'a [TokenTree],
    props: Ident,
    generics: Generics,
    where_clause: &'a [TokenTree],
    fields: Vec<Field>,
}

pub(crate) fn component(args: TokenStream, item: TokenStream) -> TokenStream {
    let t: Vec<TokenTree> = item.into_iter().collect();
    let mut errors = Vec::new();
    if let Some(tt) = args.into_iter().next() {
        errors.push(Error::new(tt.span(), "`#[component]` takes no arguments"));
    }
    let out = match FnItem::parse(&t) {
        Ok(f) => f.expand(&mut errors),
        Err(e) => {
            errors.push(e);
            t
        }
    };
    finish(errors, out)
}

pub(crate) fn derive(item: TokenStream) -> TokenStream {
    let t: Vec<TokenTree> = item.into_iter().collect();
    let mut errors = Vec::new();
    let mut out = Vec::new();
    match struct_model(&t, "Props", &mut errors) {
        Ok(model) => {
            refuse_key(&model.fields, &mut errors);
            machinery(&model, &mut out);
        }
        Err(e) => errors.push(e),
    }
    finish(errors, out)
}

/// A prop named `key`: markup's `key={..}` is the tag's identity (`Keyed`), which TSX never hands
/// a component either.
fn refuse_key(fields: &[Field], errors: &mut Vec<Error>) {
    for f in fields
        .iter()
        .filter(|f| f.name.to_string().trim_start_matches("r#") == "key")
    {
        errors.push(Error::new(
            f.name.span(),
            "a prop can't be named `key`: `key={..}` is the tag's identity among what markup builds again, never a prop, as in TSX; name it otherwise",
        ));
    }
}

/// `#[derive(Prop)]`: `impl IntoProp<Prop<T>> for T`, so a `Prop<T>` takes a plain `T` as well as
/// a signal or a closure (whose impls are blanket ones; this one can't be).
pub(crate) fn derive_prop(item: TokenStream) -> TokenStream {
    let t: Vec<TokenTree> = item.into_iter().collect();
    let cs = Span::call_site();
    let (_, _, mut k) = attrs_and_vis(&t);
    if !["struct", "enum", "union"]
        .iter()
        .any(|kw| is_ident(t.get(k), kw))
    {
        let span = t.get(k).map_or(cs, TokenTree::span);
        return finish(
            vec![Error::new(span, "`Prop` derives on types")],
            Vec::new(),
        );
    }
    k += 1;
    let Some(TokenTree::Ident(name)) = t.get(k) else {
        return finish(vec![Error::new(cs, "expected the type's name")], Vec::new());
    };
    k += 1;
    let mut generics_inner: &[TokenTree] = &[];
    if is_punct(t.get(k), '<') {
        let Some(end) = angle_end(&t, k) else {
            return finish(vec![Error::new(t[k].span(), "unclosed `<`")], Vec::new());
        };
        generics_inner = &t[k + 1..end];
        k = end + 1;
    }
    if is_group(t.get(k), Delimiter::Parenthesis) {
        k += 1;
    }
    let where_end = t[k..]
        .iter()
        .position(|tt| is_group(Some(tt), Delimiter::Brace) || is_punct(Some(tt), ';'))
        .map_or(t.len(), |p| k + p);
    let g = generics(generics_inner);
    let mut out = Vec::new();
    prop_impl(&mut out, name, &g, &t[k..where_end]);
    stand_in_impl(&mut out, name, &g, &t[k..where_end]);
    finish(Vec::new(), out)
}

/// `impl<G..> StandIn for T<G..> where for<'__s> T<G..>: Default, .. { fn stand_in() -> Self {
/// Default::default() } }`: an `Option` of the type leaves its prop out, a plain read giving the
/// default meanwhile. The bound under a binder is checked where the impl is used, so a type without
/// `Default` derives `Prop` as before and is told it needs one only when an `Option` of it is given.
fn stand_in_impl(out: &mut Tokens, name: &Ident, g: &Generics, where_clause: &[TokenTree]) {
    let cs = Span::call_site();
    let mut ty = Vec::new();
    type_path(&mut ty, name, g.args.iter().cloned());
    let mut default = Vec::new();
    for seg in ["core", "default", "Default"] {
        tokens::op(&mut default, "::", cs);
        tokens::ident(&mut default, seg, cs);
    }
    tokens::ident(out, "impl", cs);
    angle_list(out, g.decls.iter().cloned());
    tokens::tarve_path(out, "__private", "StandIn", cs);
    tokens::ident(out, "for", cs);
    out.extend(ty.iter().cloned());
    let rest: &[TokenTree] = match where_clause {
        [TokenTree::Ident(w), rest @ ..] if w.to_string() == "where" => rest,
        _ => &[],
    };
    tokens::ident(out, "where", cs);
    tokens::ident(out, "for", cs);
    tokens::op(out, "<", cs);
    out.push(TokenTree::Punct(proc_macro::Punct::new(
        '\'',
        proc_macro::Spacing::Joint,
    )));
    tokens::ident(out, "__s", cs);
    tokens::op(out, ">", cs);
    out.extend(ty);
    tokens::op(out, ":", cs);
    out.extend(default.iter().cloned());
    if !rest.is_empty() {
        tokens::op(out, ",", cs);
        out.extend(rest.iter().cloned());
    }
    let mut body = Vec::new();
    inline(&mut body);
    tokens::ident(&mut body, "fn", cs);
    tokens::ident(&mut body, "stand_in", cs);
    tokens::group(&mut body, Delimiter::Parenthesis, Vec::new(), cs);
    tokens::op(&mut body, "->", cs);
    tokens::ident(&mut body, "Self", cs);
    let mut value = default;
    tokens::op(&mut value, "::", cs);
    tokens::ident(&mut value, "default", cs);
    tokens::group(&mut value, Delimiter::Parenthesis, Vec::new(), cs);
    tokens::group(&mut body, Delimiter::Brace, value, cs);
    tokens::group(out, Delimiter::Brace, body, cs);
}

/// `impl<G..> IntoProp<Prop<T<G..>>> for T<G..> where .. { fn into_prop(self) -> .. { Prop::Static(self) } }`
fn prop_impl(out: &mut Tokens, name: &Ident, g: &Generics, where_clause: &[TokenTree]) {
    let cs = Span::call_site();
    let mut ty = Vec::new();
    type_path(&mut ty, name, g.args.iter().cloned());
    let mut prop = Vec::new();
    tokens::tarve_path(&mut prop, "__private", "Prop", cs);
    angle_list(&mut prop, [ty.clone()]);
    tokens::ident(out, "impl", cs);
    angle_list(out, g.decls.iter().cloned());
    tokens::tarve_path(out, "__private", "IntoProp", cs);
    angle_list(out, [prop.clone()]);
    tokens::ident(out, "for", cs);
    out.extend(ty);
    out.extend(where_clause.iter().cloned());
    let mut body = Vec::new();
    inline(&mut body);
    tokens::ident(&mut body, "fn", cs);
    tokens::ident(&mut body, "into_prop", cs);
    let mut params = Vec::new();
    tokens::ident(&mut params, "self", cs);
    tokens::group(&mut body, Delimiter::Parenthesis, params, cs);
    tokens::op(&mut body, "->", cs);
    body.extend(prop);
    let mut value = Vec::new();
    tokens::tarve_path(&mut value, "__private", "Prop", cs);
    tokens::op(&mut value, "::", cs);
    tokens::ident(&mut value, "Static", cs);
    let mut arg = Vec::new();
    tokens::ident(&mut arg, "self", cs);
    tokens::group(&mut value, Delimiter::Parenthesis, arg, cs);
    tokens::group(&mut body, Delimiter::Brace, value, cs);
    tokens::group(out, Delimiter::Brace, body, cs);
}

/// `#[derive(Options)]` on a struct of options an object literal writes (`{ tint: "red" }`):
/// `Default` from the field defaults (`#[prop(default = ..)]`, else `Default::default()`; every
/// field is optional), a setter per field taking `impl IntoProp<T>` (`#[prop(into)]`:
/// `impl Into<T>`), `spread`, `FromOptions`, a `Member` per field (nested object literals) and the
/// plain `Prop` value.
pub(crate) fn derive_options(item: TokenStream) -> TokenStream {
    let t: Vec<TokenTree> = item.into_iter().collect();
    let mut errors = Vec::new();
    let mut out = Vec::new();
    match struct_model(&t, "Options", &mut errors) {
        Ok(m) => options(&m, &mut out),
        Err(e) => errors.push(e),
    }
    finish(errors, out)
}

fn options(m: &Model, out: &mut Tokens) {
    let cs = Span::call_site();
    let args = || m.generics.args.iter().cloned();
    let header = |out: &mut Tokens, trait_path: Option<Tokens>| {
        tokens::ident(out, "impl", cs);
        angle_list(out, m.generics.decls.iter().cloned());
        if let Some(path) = trait_path {
            out.extend(path);
            tokens::ident(out, "for", cs);
        }
        type_path(out, &m.props, args());
        out.extend(m.where_clause.iter().cloned());
    };
    let value = Ident::new("value", Span::mixed_site());
    let field_of_self = |name: &Ident| {
        let mut field = Vec::new();
        tokens::ident(&mut field, "self", cs);
        tokens::op(&mut field, ".", cs);
        field.push(name.clone().into());
        field
    };

    // impl Default { fn default() -> Self { Name { a: <default>, .. } } }
    let mut default_path = Vec::new();
    for seg in ["core", "default", "Default"] {
        tokens::op(&mut default_path, "::", cs);
        tokens::ident(&mut default_path, seg, cs);
    }
    header(out, Some(default_path.clone()));
    let mut init = Vec::new();
    for f in &m.fields {
        init.push(f.name.clone().into());
        tokens::op(&mut init, ":", cs);
        match &f.kind {
            Kind::Default(default) => {
                tokens::group(&mut init, Delimiter::Brace, default.clone(), cs)
            }
            Kind::Required | Kind::DefaultTrait => {
                init.extend(default_path.iter().cloned());
                tokens::op(&mut init, "::", cs);
                tokens::ident(&mut init, "default", f.name.span());
                tokens::group(&mut init, Delimiter::Parenthesis, Vec::new(), f.name.span());
            }
        }
        tokens::op(&mut init, ",", cs);
    }
    let mut ctor = vec![m.props.clone().into()];
    tokens::group(&mut ctor, Delimiter::Brace, init, cs);
    let mut body = Vec::new();
    inline(&mut body);
    tokens::ident(&mut body, "fn", cs);
    tokens::ident(&mut body, "default", cs);
    tokens::group(&mut body, Delimiter::Parenthesis, Vec::new(), cs);
    tokens::op(&mut body, "->", cs);
    tokens::ident(&mut body, "Self", cs);
    tokens::group(&mut body, Delimiter::Brace, ctor, cs);
    tokens::group(out, Delimiter::Brace, body, cs);

    // Setters: fn a(mut self, value: impl IntoProp<A>) -> Self { self.a = ..; self }, spread.
    allow(out, &["non_snake_case"]);
    header(out, None);
    let mut body = Vec::new();
    for f in &m.fields {
        body.extend(f.docs.iter().cloned());
        inline(&mut body);
        body.extend(m.vis.iter().cloned());
        tokens::ident(&mut body, "fn", cs);
        body.push(f.name.clone().into());
        let mut sig = Vec::new();
        tokens::ident(&mut sig, "mut", cs);
        tokens::ident(&mut sig, "self", cs);
        tokens::op(&mut sig, ",", cs);
        sig.push(value.clone().into());
        tokens::op(&mut sig, ":", cs);
        tokens::ident(&mut sig, "impl", cs);
        let mut converted = Vec::new();
        if f.into {
            for seg in ["core", "convert", "Into"] {
                tokens::op(&mut sig, "::", cs);
                tokens::ident(&mut sig, seg, cs);
            }
            for seg in ["core", "convert", "Into", "into"] {
                tokens::op(&mut converted, "::", cs);
                tokens::ident(&mut converted, seg, cs);
            }
        } else {
            tokens::tarve_path(&mut sig, "__private", "IntoProp", cs);
            tokens::tarve_path(&mut converted, "__private", "IntoProp", cs);
            tokens::op(&mut converted, "::", cs);
            tokens::ident(&mut converted, "into_prop", cs);
        }
        tokens::op(&mut sig, "<", cs);
        sig.extend(f.ty.iter().cloned());
        tokens::op(&mut sig, ">", cs);
        tokens::group(
            &mut converted,
            Delimiter::Parenthesis,
            one(value.clone()),
            cs,
        );
        tokens::group(&mut body, Delimiter::Parenthesis, sig, f.name.span());
        tokens::op(&mut body, "->", cs);
        tokens::ident(&mut body, "Self", cs);
        let mut fn_body = field_of_self(&f.name);
        tokens::op(&mut fn_body, "=", cs);
        fn_body.extend(converted);
        tokens::op(&mut fn_body, ";", cs);
        tokens::ident(&mut fn_body, "self", cs);
        tokens::group(&mut body, Delimiter::Brace, fn_body, cs);
    }
    // spread(base): `{ ...base }`, every field from `base`. A field named `spread` keeps its setter.
    if !m.fields.iter().any(|f| f.name.to_string() == "spread") {
        let base = Ident::new("base", Span::mixed_site());
        inline(&mut body);
        body.extend(m.vis.iter().cloned());
        tokens::ident(&mut body, "fn", cs);
        tokens::ident(&mut body, "spread", cs);
        let mut sig = Vec::new();
        tokens::ident(&mut sig, "self", cs);
        tokens::op(&mut sig, ",", cs);
        sig.push(base.clone().into());
        tokens::op(&mut sig, ":", cs);
        tokens::ident(&mut sig, "Self", cs);
        tokens::group(&mut body, Delimiter::Parenthesis, sig, cs);
        tokens::op(&mut body, "->", cs);
        tokens::ident(&mut body, "Self", cs);
        tokens::group(&mut body, Delimiter::Brace, one(base), cs);
    }
    tokens::group(out, Delimiter::Brace, body, cs);

    // impl FromOptions { type Options = Self; fn from_options(options: Self) -> Self }
    let mut from = Vec::new();
    tokens::tarve_path(&mut from, "__private", "FromOptions", cs);
    header(out, Some(from));
    let mut body = Vec::new();
    tokens::ident(&mut body, "type", cs);
    tokens::ident(&mut body, "Options", cs);
    tokens::op(&mut body, "=", cs);
    tokens::ident(&mut body, "Self", cs);
    tokens::op(&mut body, ";", cs);
    inline(&mut body);
    tokens::ident(&mut body, "fn", cs);
    tokens::ident(&mut body, "from_options", cs);
    let mut sig = Vec::new();
    sig.push(value.clone().into());
    tokens::op(&mut sig, ":", cs);
    tokens::ident(&mut sig, "Self", cs);
    tokens::group(&mut body, Delimiter::Parenthesis, sig, cs);
    tokens::op(&mut body, "->", cs);
    tokens::ident(&mut body, "Self", cs);
    tokens::group(&mut body, Delimiter::Brace, one(value.clone()), cs);
    tokens::group(out, Delimiter::Brace, body, cs);

    // impl Member<{ key("a") }> { fn member(mut self, value: A) -> Self { self.a = value; self } }
    for f in &m.fields {
        let mut path = Vec::new();
        member_trait(&mut path, &f.name);
        header(out, Some(path));
        let mut call = field_of_self(&f.name);
        tokens::op(&mut call, "=", cs);
        call.push(value.clone().into());
        tokens::op(&mut call, ";", cs);
        tokens::ident(&mut call, "self", cs);
        member_body(out, &f.ty, one(Ident::new("Self", cs)), true, call);
    }

    prop_impl(out, &m.props, &m.generics, m.where_clause);
    stand_in_impl(out, &m.props, &m.generics, m.where_clause);
}

fn finish(errors: Vec<Error>, body: Tokens) -> TokenStream {
    let mut out = Vec::new();
    for e in &errors {
        e.emit(&mut out);
    }
    out.extend(body);
    out.into_iter().collect()
}

fn is_group(tt: Option<&TokenTree>, delimiter: Delimiter) -> bool {
    matches!(tt, Some(TokenTree::Group(g)) if g.delimiter() == delimiter)
}

/// Leading `#[...]` attributes, then `pub` / `pub(...)`: (attributes, visibility, index after).
fn attrs_and_vis(t: &[TokenTree]) -> (&[TokenTree], &[TokenTree], usize) {
    let mut k = 0;
    while is_punct(t.get(k), '#') && is_group(t.get(k + 1), Delimiter::Bracket) {
        k += 2;
    }
    let attrs_end = k;
    if is_ident(t.get(k), "pub") {
        k += 1;
        if is_group(t.get(k), Delimiter::Parenthesis) {
            k += 1;
        }
    }
    (&t[..attrs_end], &t[attrs_end..k], k)
}

struct FnItem<'a> {
    attrs: &'a [TokenTree],
    /// Everything after the attributes.
    item: &'a [TokenTree],
    vis: &'a [TokenTree],
    /// `const`, `async`, `unsafe`, `extern "C"`, then `fn`.
    head: &'a [TokenTree],
    name: Ident,
    generics: &'a [TokenTree],
    generics_inner: &'a [TokenTree],
    params: &'a Group,
    ret: &'a [TokenTree],
    where_clause: &'a [TokenTree],
    body: &'a TokenTree,
}

impl<'a> FnItem<'a> {
    fn parse(t: &'a [TokenTree]) -> Result<Self, Error> {
        let (attrs, vis, mut k) = attrs_and_vis(t);
        let head_start = k;
        while k < t.len() && !is_ident(t.get(k), "fn") {
            k += 1;
        }
        let at = |k: usize| t.get(k).map_or_else(Span::call_site, TokenTree::span);
        if k == t.len() {
            return Err(Error::new(at(0), "`#[component]` goes on a function"));
        }
        k += 1;
        let head = &t[head_start..k];
        let Some(TokenTree::Ident(name)) = t.get(k) else {
            return Err(Error::new(at(k), "expected the component's name"));
        };
        k += 1;
        let generics_start = k;
        let mut generics_inner: &[TokenTree] = &[];
        if is_punct(t.get(k), '<') {
            let end = angle_end(t, k).ok_or_else(|| Error::new(at(k), "unclosed `<`"))?;
            generics_inner = &t[k + 1..end];
            k = end + 1;
        }
        let generics = &t[generics_start..k];
        let Some(TokenTree::Group(params)) = t
            .get(k)
            .filter(|tt| is_group(Some(tt), Delimiter::Parenthesis))
        else {
            return Err(Error::new(at(k), "expected the component's parameters"));
        };
        k += 1;
        let Some(body) = t
            .last()
            .filter(|tt| t.len() > k && is_group(Some(tt), Delimiter::Brace))
        else {
            return Err(Error::new(at(t.len() - 1), "expected the component's body"));
        };
        let sig = &t[k..t.len() - 1];
        let w = sig
            .iter()
            .position(|tt| is_ident(Some(tt), "where"))
            .unwrap_or(sig.len());
        Ok(FnItem {
            attrs,
            item: &t[attrs.len()..],
            vis,
            head,
            name: name.clone(),
            generics,
            generics_inner,
            params,
            ret: &sig[..w],
            where_clause: &sig[w..],
            body,
        })
    }

    fn expand(&self, errors: &mut Vec<Error>) -> Tokens {
        let cs = Span::call_site();
        let mut out = Vec::new();
        let inner: Vec<TokenTree> = self.params.stream().into_iter().collect();
        if inner.is_empty() {
            out.extend(self.attrs.iter().cloned());
            allow(&mut out, &["non_snake_case"]);
            out.extend(self.item.iter().cloned());
            return out;
        }
        let model = Model {
            owner: format!("<{}>", self.name),
            vis: self.vis,
            props: Ident::new(&format!("{}Props", self.name), self.name.span()),
            generics: generics(self.generics_inner),
            where_clause: self.where_clause,
            fields: params(&inner, errors),
        };
        refuse_key(&model.fields, errors);

        // The props struct.
        doc(&mut out, &format!(" Props of [`{}`].", self.name));
        allow(&mut out, &["non_snake_case"]);
        out.extend(self.vis.iter().cloned());
        tokens::ident(&mut out, "struct", cs);
        out.push(model.props.clone().into());
        angle_list(&mut out, model.generics.decls.iter().cloned());
        out.extend(self.where_clause.iter().cloned());
        let mut fields = Vec::new();
        for f in &model.fields {
            fields.extend(f.docs.iter().cloned());
            fields.extend(self.vis.iter().cloned());
            fields.push(f.name.clone().into());
            tokens::op(&mut fields, ":", cs);
            fields.extend(f.ty.iter().cloned());
            tokens::op(&mut fields, ",", cs);
        }
        tokens::group(&mut out, Delimiter::Brace, fields, cs);

        machinery(&model, &mut out);

        // The function, taking the props struct apart in its parameter.
        out.extend(self.attrs.iter().cloned());
        allow(&mut out, &["non_snake_case"]);
        out.extend(self.vis.iter().cloned());
        out.extend(self.head.iter().cloned());
        out.push(self.name.clone().into());
        out.extend(self.generics.iter().cloned());
        let mut pattern = vec![model.props.clone().into()];
        let mut bindings = Vec::new();
        for f in &model.fields {
            if f.mutable {
                tokens::ident(&mut bindings, "mut", f.name.span());
            }
            bindings.push(f.name.clone().into());
            tokens::op(&mut bindings, ",", cs);
        }
        tokens::group(&mut pattern, Delimiter::Brace, bindings, cs);
        tokens::op(&mut pattern, ":", cs);
        type_path(
            &mut pattern,
            &model.props,
            model.generics.args.iter().cloned(),
        );
        tokens::group(
            &mut out,
            Delimiter::Parenthesis,
            pattern,
            self.params.span(),
        );
        out.extend(self.ret.iter().cloned());
        out.extend(self.where_clause.iter().cloned());
        out.push(self.body.clone());
        out
    }
}

/// `#[derive(Props)]` or `#[derive(Options)]` (`derive`) on `struct Name<..> where .. { fields }`.
fn struct_model<'a>(
    t: &'a [TokenTree],
    derive: &str,
    errors: &mut Vec<Error>,
) -> Result<Model<'a>, Error> {
    let (_, vis, mut k) = attrs_and_vis(t);
    if !is_ident(t.get(k), "struct") {
        return Err(Error::new(
            t.get(k).map_or_else(Span::call_site, TokenTree::span),
            format!("`{derive}` derives on structs"),
        ));
    }
    k += 1;
    let Some(TokenTree::Ident(name)) = t.get(k) else {
        return Err(Error::new(Span::call_site(), "expected the struct's name"));
    };
    k += 1;
    let mut generics_inner: &[TokenTree] = &[];
    if is_punct(t.get(k), '<') {
        let end = angle_end(t, k).ok_or_else(|| Error::new(t[k].span(), "unclosed `<`"))?;
        generics_inner = &t[k + 1..end];
        k = end + 1;
    }
    let body = t[k..]
        .iter()
        .position(|tt| is_group(Some(tt), Delimiter::Brace))
        .map(|p| k + p);
    let Some(TokenTree::Group(body_group)) = body.and_then(|b| t.get(b)) else {
        return Err(Error::new(
            name.span(),
            format!("`{derive}` needs a struct with named fields"),
        ));
    };
    let inner: Vec<TokenTree> = body_group.stream().into_iter().collect();
    let mut fields = Vec::new();
    for field in split_commas(&inner) {
        let (attrs, _, f) = attrs_and_vis(field);
        let (Some(TokenTree::Ident(fname)), true) = (field.get(f), is_punct(field.get(f + 1), ':'))
        else {
            if let Some(tt) = field.first() {
                errors.push(Error::new(tt.span(), "expected `name: Type`"));
            }
            continue;
        };
        let (docs, opts) = field_attrs(attrs, false, errors);
        fields.push(new_field(
            docs,
            fname.clone(),
            field[f + 2..].to_vec(),
            opts,
            false,
            errors,
        ));
    }
    Ok(Model {
        owner: name.to_string(),
        vis,
        props: name.clone(),
        generics: generics(generics_inner),
        where_clause: &t[k..body.unwrap_or(k)],
        fields,
    })
}

fn params(inner: &[TokenTree], errors: &mut Vec<Error>) -> Vec<Field> {
    let mut fields = Vec::new();
    for param in split_commas(inner) {
        let (attrs, _, k) = attrs_and_vis(param);
        let rest = &param[k..];
        let mutable = is_ident(rest.first(), "mut");
        let p = usize::from(mutable);
        let named = is_punct(rest.get(p + 1), ':') && !is_path_sep(rest, p + 1);
        let (Some(TokenTree::Ident(name)), true) = (rest.get(p), named) else {
            if let Some(tt) = rest.first().or(param.first()) {
                errors.push(Error::new(
                    tt.span(),
                    "component props are written `name: Type`",
                ));
            }
            continue;
        };
        if matches!(name.to_string().as_str(), "self" | "_") {
            errors.push(Error::new(
                name.span(),
                "component props are written `name: Type`",
            ));
            continue;
        }
        let (docs, opts) = field_attrs(attrs, true, errors);
        fields.push(new_field(
            docs,
            name.clone(),
            rest[p + 2..].to_vec(),
            opts,
            mutable,
            errors,
        ));
    }
    fields
}

/// Doc comments are kept for the field and its setter; `#[prop(...)]` sets options. Other
/// attributes are errors on parameters (`strict`) and left alone on struct fields.
fn field_attrs(attrs: &[TokenTree], strict: bool, errors: &mut Vec<Error>) -> (Tokens, Opts) {
    let mut docs = Vec::new();
    let mut opts = Opts::default();
    for pair in attrs.chunks(2) {
        let [_, TokenTree::Group(g)] = pair else {
            continue;
        };
        let inner: Vec<TokenTree> = g.stream().into_iter().collect();
        if is_ident(inner.first(), "doc") {
            docs.extend(pair.iter().cloned());
        } else if is_ident(inner.first(), "prop") {
            match inner.as_slice() {
                [_, TokenTree::Group(args)] if args.delimiter() == Delimiter::Parenthesis => {
                    prop_opts(args, &mut opts, errors);
                }
                _ => errors.push(Error::new(
                    g.span(),
                    "expected `#[prop(into, optional, default = value)]`",
                )),
            }
        } else if strict {
            errors.push(Error::range(
                pair[0].span(),
                g.span(),
                "only doc comments and `#[prop(...)]` go on component props",
            ));
        }
    }
    (docs, opts)
}

fn prop_opts(args: &Group, opts: &mut Opts, errors: &mut Vec<Error>) {
    let inner: Vec<TokenTree> = args.stream().into_iter().collect();
    for opt in split_commas(&inner) {
        match opt {
            [TokenTree::Ident(id)] if id.to_string() == "into" => opts.into = true,
            [TokenTree::Ident(id)] if id.to_string() == "optional" => opts.optional = true,
            [TokenTree::Ident(id), TokenTree::Punct(eq), value @ ..]
                if id.to_string() == "default" && eq.as_char() == '=' && !value.is_empty() =>
            {
                opts.default = Some(value.to_vec());
            }
            [first, ..] => errors.push(Error::new(
                first.span(),
                "expected `into`, `optional` or `default = value`",
            )),
            [] => {}
        }
    }
}

fn new_field(
    docs: Tokens,
    name: Ident,
    ty: Tokens,
    opts: Opts,
    mutable: bool,
    errors: &mut Vec<Error>,
) -> Field {
    if name.to_string() == "spread" {
        errors.push(Error::new(
            name.span(),
            "`spread` is reserved for `{...props}`",
        ));
    }
    if let Some(tt) = ty.iter().find(|tt| is_ident(Some(tt), "impl")) {
        errors.push(Error::new(
            tt.span(),
            "props can't be `impl Trait`; use a generic parameter",
        ));
    }
    let kind = match opts.default {
        Some(value) => Kind::Default(value),
        None if opts.optional || is_option(&ty) => Kind::DefaultTrait,
        None => Kind::Required,
    };
    Field {
        docs,
        name,
        ty,
        kind,
        into: opts.into,
        mutable,
    }
}

/// `Option<T>`, `std::option::Option<T>`, `::core::option::Option<T>`.
fn is_option(ty: &[TokenTree]) -> bool {
    let Some(lt) = ty.iter().position(|tt| is_punct(Some(tt), '<')) else {
        return false;
    };
    lt > 0
        && is_ident(ty.get(lt - 1), "Option")
        && is_punct(ty.last(), '>')
        && ty[..lt - 1]
            .iter()
            .all(|tt| matches!(tt, TokenTree::Ident(_)) || is_punct(Some(tt), ':'))
}

fn generics(inner: &[TokenTree]) -> Generics {
    let mut g = Generics::default();
    for param in split_commas(inner) {
        let arg = if is_punct(param.first(), '\'') {
            &param[..2.min(param.len())]
        } else if is_ident(param.first(), "const") {
            &param[1..2.min(param.len())]
        } else {
            &param[..1]
        };
        let mut depth = 0isize;
        let mut end = param.len();
        for (k, tt) in param.iter().enumerate() {
            let TokenTree::Punct(p) = tt else { continue };
            match p.as_char() {
                '<' => depth += 1,
                '>' if !(k > 0 && is_punct(param.get(k - 1), '-')) => depth -= 1,
                '=' if depth == 0 => {
                    end = k;
                    break;
                }
                _ => {}
            }
        }
        g.decls.push(param[..end].to_vec());
        g.args.push(arg.to_vec());
    }
    g
}

fn allow(out: &mut Tokens, lints: &[&str]) {
    let cs = Span::call_site();
    let mut list = Vec::new();
    for (k, lint) in lints.iter().enumerate() {
        if k > 0 {
            tokens::op(&mut list, ",", cs);
        }
        tokens::ident(&mut list, lint, cs);
    }
    let mut attr = Vec::new();
    tokens::ident(&mut attr, "allow", cs);
    tokens::group(&mut attr, Delimiter::Parenthesis, list, cs);
    tokens::op(out, "#", cs);
    tokens::group(out, Delimiter::Bracket, attr, cs);
}

fn doc(out: &mut Tokens, text: &str) {
    let cs = Span::call_site();
    let mut attr = Vec::new();
    tokens::ident(&mut attr, "doc", cs);
    tokens::op(&mut attr, "=", cs);
    tokens::string(&mut attr, text, cs);
    tokens::op(out, "#", cs);
    tokens::group(out, Delimiter::Bracket, attr, cs);
}

fn hidden(out: &mut Tokens) {
    let cs = Span::call_site();
    let mut attr = Vec::new();
    tokens::ident(&mut attr, "doc", cs);
    let mut arg = Vec::new();
    tokens::ident(&mut arg, "hidden", cs);
    tokens::group(&mut attr, Delimiter::Parenthesis, arg, cs);
    tokens::op(out, "#", cs);
    tokens::group(out, Delimiter::Bracket, attr, cs);
}

fn inline(out: &mut Tokens) {
    let cs = Span::call_site();
    let mut attr = Vec::new();
    tokens::ident(&mut attr, "inline", cs);
    tokens::op(out, "#", cs);
    tokens::group(out, Delimiter::Bracket, attr, cs);
}

/// `<a, b>`, or nothing when empty.
fn angle_list(out: &mut Tokens, items: impl IntoIterator<Item = Tokens>) {
    let cs = Span::call_site();
    let mut items = items.into_iter().peekable();
    if items.peek().is_none() {
        return;
    }
    tokens::op(out, "<", cs);
    for item in items {
        out.extend(item);
        tokens::op(out, ",", cs);
    }
    tokens::op(out, ">", cs);
}

fn type_path(out: &mut Tokens, name: &Ident, args: impl IntoIterator<Item = Tokens>) {
    out.push(name.clone().into());
    angle_list(out, args);
}

fn one(tt: impl Into<TokenTree>) -> Tokens {
    vec![tt.into()]
}

/// `(T,)`
fn set_state(ty: &Tokens) -> Tokens {
    let mut inner = ty.clone();
    tokens::op(&mut inner, ",", Span::call_site());
    let mut out = Vec::with_capacity(1);
    tokens::group(&mut out, Delimiter::Parenthesis, inner, Span::call_site());
    out
}

fn unit() -> Tokens {
    let mut out = Vec::with_capacity(1);
    tokens::group(
        &mut out,
        Delimiter::Parenthesis,
        Vec::new(),
        Span::call_site(),
    );
    out
}

/// The builder, one trait per required prop (its error message names the prop), and the
/// `Props`/`Build` impls.
fn machinery(m: &Model, out: &mut Tokens) {
    let cs = Span::call_site();
    let builder = Ident::new(&format!("{}Builder", m.props), m.props.span());
    let required: Vec<usize> = (0..m.fields.len())
        .filter(|&k| matches!(m.fields[k].kind, Kind::Required))
        .collect();
    let states: Vec<Tokens> = (0..required.len())
        .map(|r| one(Ident::new(&format!("__S{r}"), cs)))
        .collect();
    let traits: Vec<Ident> = required
        .iter()
        .map(|&k| {
            let name = m.fields[k].name.to_string();
            Ident::new(
                &format!("__{}_{}", m.props, name.trim_start_matches("r#")),
                m.fields[k].name.span(),
            )
        })
        .collect();
    let args = || m.generics.args.iter().cloned();
    let builder_ty =
        |out: &mut Tokens, states: Vec<Tokens>| type_path(out, &builder, args().chain(states));
    let marker = !m.generics.args.is_empty();
    let marker_ident = || Ident::new("__marker", cs);
    let phantom = |out: &mut Tokens| {
        for seg in ["core", "marker", "PhantomData"] {
            tokens::op(out, "::", cs);
            tokens::ident(out, seg, cs);
        }
    };
    let value = Ident::new("value", Span::mixed_site());

    // struct Builder<G.., __S0..> { required: __Sn, optional: Option<T>, __marker }
    hidden(out);
    allow(out, &["non_snake_case", "non_camel_case_types"]);
    out.extend(m.vis.iter().cloned());
    tokens::ident(out, "struct", cs);
    out.push(builder.clone().into());
    angle_list(
        out,
        m.generics
            .decls
            .iter()
            .cloned()
            .chain(states.iter().cloned()),
    );
    out.extend(m.where_clause.iter().cloned());
    let mut body = Vec::new();
    for (k, f) in m.fields.iter().enumerate() {
        body.push(f.name.clone().into());
        tokens::op(&mut body, ":", cs);
        match required.iter().position(|&r| r == k) {
            Some(r) => body.extend(states[r].iter().cloned()),
            None => {
                for seg in ["core", "option", "Option"] {
                    tokens::op(&mut body, "::", cs);
                    tokens::ident(&mut body, seg, cs);
                }
                tokens::op(&mut body, "<", cs);
                body.extend(f.ty.iter().cloned());
                tokens::op(&mut body, ">", cs);
            }
        }
        tokens::op(&mut body, ",", cs);
    }
    if marker {
        body.push(marker_ident().into());
        tokens::op(&mut body, ":", cs);
        phantom(&mut body);
        tokens::op(&mut body, "<", cs);
        tokens::ident(&mut body, "fn", cs);
        tokens::group(&mut body, Delimiter::Parenthesis, Vec::new(), cs);
        tokens::op(&mut body, "->", cs);
        type_path(&mut body, &m.props, args());
        tokens::op(&mut body, ">", cs);
    }
    tokens::group(out, Delimiter::Brace, body, cs);

    // One trait per required prop, implemented once the prop is set.
    for (r, &k) in required.iter().enumerate() {
        let name = &m.fields[k].name;
        hidden(out);
        allow(out, &["non_camel_case_types"]);
        let mut attr = Vec::new();
        tokens::ident(&mut attr, "diagnostic", cs);
        tokens::op(&mut attr, "::", cs);
        tokens::ident(&mut attr, "on_unimplemented", cs);
        let mut list = Vec::new();
        tokens::ident(&mut list, "message", cs);
        tokens::op(&mut list, "=", cs);
        tokens::string(
            &mut list,
            &format!("missing required prop `{name}` for `{}`", m.owner),
            cs,
        );
        tokens::op(&mut list, ",", cs);
        tokens::ident(&mut list, "label", cs);
        tokens::op(&mut list, "=", cs);
        tokens::string(&mut list, &format!("`{name}` is required"), cs);
        tokens::group(&mut attr, Delimiter::Parenthesis, list, cs);
        tokens::op(out, "#", cs);
        tokens::group(out, Delimiter::Bracket, attr, cs);
        out.extend(m.vis.iter().cloned());
        tokens::ident(out, "trait", cs);
        out.push(traits[r].clone().into());
        tokens::op(out, "<", cs);
        tokens::ident(out, "T", cs);
        tokens::op(out, ">", cs);
        let mut decl = Vec::new();
        get_signature(&mut decl);
        tokens::op(&mut decl, ";", cs);
        tokens::group(out, Delimiter::Brace, decl, cs);

        tokens::ident(out, "impl", cs);
        tokens::op(out, "<", cs);
        tokens::ident(out, "T", cs);
        tokens::op(out, ">", cs);
        out.push(traits[r].clone().into());
        tokens::op(out, "<", cs);
        tokens::ident(out, "T", cs);
        tokens::op(out, ">", cs);
        tokens::ident(out, "for", cs);
        tokens::group(
            out,
            Delimiter::Parenthesis,
            vec![Ident::new("T", cs).into(), comma(cs)],
            cs,
        );
        let mut imp = Vec::new();
        inline(&mut imp);
        get_signature(&mut imp);
        let mut get = Vec::new();
        tokens::ident(&mut get, "self", cs);
        tokens::op(&mut get, ".", cs);
        get.push(proc_macro::Literal::usize_unsuffixed(0).into());
        tokens::group(&mut imp, Delimiter::Brace, get, cs);
        tokens::group(out, Delimiter::Brace, imp, cs);
    }

    // impl Props for Props<G..> { type Builder = Builder<G.., (), ..>; fn builder() }
    tokens::ident(out, "impl", cs);
    angle_list(out, m.generics.decls.iter().cloned());
    tokens::tarve_path(out, "__private", "Props", cs);
    tokens::ident(out, "for", cs);
    type_path(out, &m.props, args());
    out.extend(m.where_clause.iter().cloned());
    let mut body = Vec::new();
    tokens::ident(&mut body, "type", cs);
    tokens::ident(&mut body, "Builder", cs);
    tokens::op(&mut body, "=", cs);
    builder_ty(&mut body, required.iter().map(|_| unit()).collect());
    tokens::op(&mut body, ";", cs);
    inline(&mut body);
    tokens::ident(&mut body, "fn", cs);
    tokens::ident(&mut body, "builder", cs);
    tokens::group(&mut body, Delimiter::Parenthesis, Vec::new(), cs);
    tokens::op(&mut body, "->", cs);
    tokens::ident(&mut body, "Self", cs);
    tokens::op(&mut body, "::", cs);
    tokens::ident(&mut body, "Builder", cs);
    let mut init = Vec::new();
    for (k, f) in m.fields.iter().enumerate() {
        init.push(f.name.clone().into());
        tokens::op(&mut init, ":", cs);
        if required.contains(&k) {
            init.extend(unit());
        } else {
            tokens::option(&mut init, "None", cs);
        }
        tokens::op(&mut init, ",", cs);
    }
    if marker {
        init.push(marker_ident().into());
        tokens::op(&mut init, ":", cs);
        phantom(&mut init);
        tokens::op(&mut init, ",", cs);
    }
    let mut ctor = vec![builder.clone().into()];
    tokens::group(&mut ctor, Delimiter::Brace, init, cs);
    tokens::group(&mut body, Delimiter::Brace, ctor, cs);
    tokens::group(out, Delimiter::Brace, body, cs);

    // Setters, valid in every state: a required prop's setter marks it set.
    allow(out, &["non_snake_case"]);
    tokens::ident(out, "impl", cs);
    angle_list(
        out,
        m.generics
            .decls
            .iter()
            .cloned()
            .chain(states.iter().cloned()),
    );
    builder_ty(out, states.clone());
    out.extend(m.where_clause.iter().cloned());
    let mut body = Vec::new();
    for (k, f) in m.fields.iter().enumerate() {
        body.extend(f.docs.iter().cloned());
        inline(&mut body);
        body.extend(m.vis.iter().cloned());
        tokens::ident(&mut body, "fn", cs);
        body.push(f.name.clone().into());
        let mut sig = Vec::new();
        let req = required.iter().position(|&r| r == k);
        if req.is_none() {
            tokens::ident(&mut sig, "mut", cs);
        }
        tokens::ident(&mut sig, "self", cs);
        tokens::op(&mut sig, ",", cs);
        sig.push(value.clone().into());
        tokens::op(&mut sig, ":", cs);
        tokens::ident(&mut sig, "impl", cs);
        if f.into {
            for seg in ["core", "convert", "Into"] {
                tokens::op(&mut sig, "::", cs);
                tokens::ident(&mut sig, seg, cs);
            }
        } else {
            tokens::tarve_path(&mut sig, "__private", "IntoProp", cs);
        }
        tokens::op(&mut sig, "<", cs);
        sig.extend(f.ty.iter().cloned());
        tokens::op(&mut sig, ">", cs);
        tokens::group(&mut body, Delimiter::Parenthesis, sig, f.name.span());
        tokens::op(&mut body, "->", cs);
        let mut converted = Vec::new();
        if f.into {
            for seg in ["core", "convert", "Into", "into"] {
                tokens::op(&mut converted, "::", cs);
                tokens::ident(&mut converted, seg, cs);
            }
        } else {
            tokens::tarve_path(&mut converted, "__private", "IntoProp", cs);
            tokens::op(&mut converted, "::", cs);
            tokens::ident(&mut converted, "into_prop", cs);
        }
        tokens::group(
            &mut converted,
            Delimiter::Parenthesis,
            one(value.clone()),
            cs,
        );
        let mut fn_body = Vec::new();
        match req {
            Some(r) => {
                let mut next = states.clone();
                next[r] = set_state(&f.ty);
                builder_ty(&mut body, next);
                let mut init = Vec::new();
                for (j, other) in m.fields.iter().enumerate() {
                    init.push(other.name.clone().into());
                    tokens::op(&mut init, ":", cs);
                    if j == k {
                        let mut set = converted.clone();
                        tokens::op(&mut set, ",", cs);
                        tokens::group(&mut init, Delimiter::Parenthesis, set, cs);
                    } else {
                        tokens::ident(&mut init, "self", cs);
                        tokens::op(&mut init, ".", cs);
                        init.push(other.name.clone().into());
                    }
                    tokens::op(&mut init, ",", cs);
                }
                if marker {
                    init.push(marker_ident().into());
                    tokens::op(&mut init, ":", cs);
                    phantom(&mut init);
                    tokens::op(&mut init, ",", cs);
                }
                fn_body.push(builder.clone().into());
                tokens::group(&mut fn_body, Delimiter::Brace, init, cs);
            }
            None => {
                tokens::ident(&mut body, "Self", cs);
                if !f.into {
                    left_out_return(&mut fn_body, &value);
                }
                tokens::ident(&mut fn_body, "self", cs);
                tokens::op(&mut fn_body, ".", cs);
                fn_body.push(f.name.clone().into());
                tokens::op(&mut fn_body, "=", cs);
                tokens::option(&mut fn_body, "Some", cs);
                tokens::group(&mut fn_body, Delimiter::Parenthesis, converted, cs);
                tokens::op(&mut fn_body, ";", cs);
                tokens::ident(&mut fn_body, "self", cs);
            }
        }
        tokens::group(&mut body, Delimiter::Brace, fn_body, cs);
    }
    // spread(props): every prop from a whole props value. A prop named `spread` is already an
    // error; leaving this out spares a second one.
    if !m.fields.iter().any(|f| f.name.to_string() == "spread") {
        spread_method(m, &builder, &required, marker, &mut body);
    }
    tokens::group(out, Delimiter::Brace, body, cs);

    // impl Keyed for Builder<G.., __S0..> {}: `key={..}` in every state.
    tokens::ident(out, "impl", cs);
    angle_list(
        out,
        m.generics
            .decls
            .iter()
            .cloned()
            .chain(states.iter().cloned()),
    );
    tokens::tarve_path(out, "__private", "Keyed", cs);
    tokens::ident(out, "for", cs);
    builder_ty(out, states.clone());
    out.extend(m.where_clause.iter().cloned());
    tokens::group(out, Delimiter::Brace, Vec::new(), cs);

    // impl Member<{ key("a") }> for Builder<G.., __S0..>: a prop by name, for an object literal
    // (`ObjectProp`), with no bound, so a prop whose type takes none costs no error.
    for (k, f) in m.fields.iter().enumerate() {
        tokens::ident(out, "impl", cs);
        angle_list(
            out,
            m.generics
                .decls
                .iter()
                .cloned()
                .chain(states.iter().cloned()),
        );
        member_trait(out, &f.name);
        tokens::ident(out, "for", cs);
        builder_ty(out, states.clone());
        out.extend(m.where_clause.iter().cloned());
        let output = match required.iter().position(|&r| r == k) {
            Some(r) => {
                let mut next = states.clone();
                next[r] = set_state(&f.ty);
                let mut ty = Vec::new();
                builder_ty(&mut ty, next);
                ty
            }
            None => one(Ident::new("Self", cs)),
        };
        let mut call = Vec::new();
        tokens::ident(&mut call, "self", cs);
        tokens::op(&mut call, ".", cs);
        call.push(f.name.clone().into());
        tokens::group(&mut call, Delimiter::Parenthesis, one(value.clone()), cs);
        member_body(out, &f.ty, output, false, call);
    }

    // impl Build for Builder<G.., __S0: __Props_a<A>, ..> { fn build(self) -> Props<G..> }
    tokens::ident(out, "impl", cs);
    let bounded = required.iter().enumerate().map(|(r, &k)| {
        let mut b = states[r].clone();
        tokens::op(&mut b, ":", cs);
        b.push(traits[r].clone().into());
        tokens::op(&mut b, "<", cs);
        b.extend(m.fields[k].ty.iter().cloned());
        tokens::op(&mut b, ">", cs);
        b
    });
    angle_list(out, m.generics.decls.iter().cloned().chain(bounded));
    tokens::tarve_path(out, "__private", "Build", cs);
    tokens::ident(out, "for", cs);
    builder_ty(out, states.clone());
    out.extend(m.where_clause.iter().cloned());
    let mut body = Vec::new();
    tokens::ident(&mut body, "type", cs);
    tokens::ident(&mut body, "Output", cs);
    tokens::op(&mut body, "=", cs);
    type_path(&mut body, &m.props, args());
    tokens::op(&mut body, ";", cs);
    inline(&mut body);
    tokens::ident(&mut body, "fn", cs);
    tokens::ident(&mut body, "build", cs);
    tokens::group(
        &mut body,
        Delimiter::Parenthesis,
        one(Ident::new("self", cs)),
        cs,
    );
    tokens::op(&mut body, "->", cs);
    type_path(&mut body, &m.props, args());
    let mut init = Vec::new();
    for (k, f) in m.fields.iter().enumerate() {
        init.push(f.name.clone().into());
        tokens::op(&mut init, ":", cs);
        let mut field = Vec::new();
        tokens::ident(&mut field, "self", cs);
        tokens::op(&mut field, ".", cs);
        field.push(f.name.clone().into());
        match &f.kind {
            Kind::Required => {
                let r = required.iter().position(|&x| x == k).unwrap_or_default();
                init.push(traits[r].clone().into());
                tokens::op(&mut init, "::", cs);
                tokens::ident(&mut init, "__get", cs);
                tokens::group(&mut init, Delimiter::Parenthesis, field, cs);
            }
            Kind::DefaultTrait => {
                tokens::option(&mut init, "unwrap_or_default", cs);
                tokens::group(&mut init, Delimiter::Parenthesis, field, cs);
            }
            Kind::Default(default) if is_prop_type(&f.ty) => {
                // `match f { Some(Prop::Static(v)) => Prop::Static(v), v => Prop::given_or(v, d) }`:
                // the default also while a reactive value leaves the prop out, unread for a fixed one.
                let v = Ident::new("v", Span::mixed_site());
                let mut fixed = Vec::new();
                tokens::tarve_path(&mut fixed, "__private", "Prop", cs);
                tokens::op(&mut fixed, "::", cs);
                tokens::ident(&mut fixed, "Static", cs);
                tokens::ident(&mut init, "match", cs);
                init.extend(field);
                let mut arms = Vec::new();
                tokens::option(&mut arms, "Some", cs);
                let mut pattern = fixed.clone();
                tokens::group(&mut pattern, Delimiter::Parenthesis, one(v.clone()), cs);
                tokens::group(&mut arms, Delimiter::Parenthesis, pattern, cs);
                tokens::op(&mut arms, "=>", cs);
                arms.extend(fixed);
                tokens::group(&mut arms, Delimiter::Parenthesis, one(v.clone()), cs);
                tokens::op(&mut arms, ",", cs);
                arms.push(v.clone().into());
                tokens::op(&mut arms, "=>", cs);
                tokens::tarve_path(&mut arms, "__private", "Prop", cs);
                tokens::op(&mut arms, "::", cs);
                tokens::ident(&mut arms, "given_or", cs);
                let mut args = vec![v.into()];
                tokens::op(&mut args, ",", cs);
                tokens::group(&mut args, Delimiter::Brace, default.clone(), cs);
                tokens::group(&mut arms, Delimiter::Parenthesis, args, cs);
                tokens::op(&mut arms, ",", cs);
                tokens::group(&mut init, Delimiter::Brace, arms, cs);
            }
            Kind::Default(default) => {
                let v = Ident::new("v", Span::mixed_site());
                tokens::ident(&mut init, "match", cs);
                init.extend(field);
                let mut arms = Vec::new();
                tokens::option(&mut arms, "Some", cs);
                tokens::group(&mut arms, Delimiter::Parenthesis, one(v.clone()), cs);
                tokens::op(&mut arms, "=>", cs);
                arms.push(v.into());
                tokens::op(&mut arms, ",", cs);
                tokens::option(&mut arms, "None", cs);
                tokens::op(&mut arms, "=>", cs);
                tokens::group(&mut arms, Delimiter::Brace, default.clone(), cs);
                tokens::op(&mut arms, ",", cs);
                tokens::group(&mut init, Delimiter::Brace, arms, cs);
            }
        }
        tokens::op(&mut init, ",", cs);
    }
    let mut ctor = vec![m.props.clone().into()];
    tokens::group(&mut ctor, Delimiter::Brace, init, cs);
    tokens::group(&mut body, Delimiter::Brace, ctor, cs);
    tokens::group(out, Delimiter::Brace, body, cs);
}

/// A `Prop<T>` (`tarve::Prop<T>`, `Prop<T>`): its last path segment before `<` is `Prop`.
fn is_prop_type(ty: &[TokenTree]) -> bool {
    ty.iter()
        .position(|tt| is_punct(Some(tt), '<'))
        .and_then(|lt| lt.checked_sub(1))
        .is_some_and(|k| matches!(&ty[k], TokenTree::Ident(id) if id.to_string() == "Prop"))
}

/// `if IntoProp::is_left_out(&value) { return self; }`: a fixed `None` that leaves the prop out is
/// as if it were not written, as `props!`'s setters take it.
fn left_out_return(out: &mut Tokens, value: &Ident) {
    let cs = Span::call_site();
    tokens::ident(out, "if", cs);
    tokens::tarve_path(out, "__private", "IntoProp", cs);
    tokens::op(out, "::", cs);
    tokens::ident(out, "is_left_out", cs);
    let mut arg = Vec::new();
    tokens::op(&mut arg, "&", cs);
    arg.push(value.clone().into());
    tokens::group(out, Delimiter::Parenthesis, arg, cs);
    let mut ret = Vec::new();
    tokens::ident(&mut ret, "return", cs);
    tokens::ident(&mut ret, "self", cs);
    tokens::op(&mut ret, ";", cs);
    tokens::group(out, Delimiter::Brace, ret, cs);
}

/// `::tarve::__private::Member<{ ::tarve::__private::key("name") }>`
fn member_trait(out: &mut Tokens, name: &Ident) {
    let cs = Span::call_site();
    tokens::tarve_path(out, "__private", "Member", cs);
    tokens::op(out, "<", cs);
    let mut key = Vec::new();
    tokens::tarve_path(&mut key, "__private", "key", cs);
    let mut arg = Vec::new();
    tokens::string(&mut arg, name.to_string().trim_start_matches("r#"), cs);
    tokens::group(&mut key, Delimiter::Parenthesis, arg, cs);
    tokens::group(out, Delimiter::Brace, key, cs);
    tokens::op(out, ">", cs);
}

/// `{ type Value = ty; type Output = output; fn member([mut] self, value: ty) -> output { call } }`
fn member_body(out: &mut Tokens, ty: &Tokens, output: Tokens, mutable: bool, call: Tokens) {
    let cs = Span::call_site();
    let mut body = Vec::new();
    tokens::ident(&mut body, "type", cs);
    tokens::ident(&mut body, "Value", cs);
    tokens::op(&mut body, "=", cs);
    body.extend(ty.iter().cloned());
    tokens::op(&mut body, ";", cs);
    tokens::ident(&mut body, "type", cs);
    tokens::ident(&mut body, "Output", cs);
    tokens::op(&mut body, "=", cs);
    body.extend(output.iter().cloned());
    tokens::op(&mut body, ";", cs);
    inline(&mut body);
    tokens::ident(&mut body, "fn", cs);
    tokens::ident(&mut body, "member", cs);
    let mut sig = Vec::new();
    if mutable {
        tokens::ident(&mut sig, "mut", cs);
    }
    tokens::ident(&mut sig, "self", cs);
    tokens::op(&mut sig, ",", cs);
    sig.push(Ident::new("value", Span::mixed_site()).into());
    tokens::op(&mut sig, ":", cs);
    sig.extend(ty.iter().cloned());
    tokens::group(&mut body, Delimiter::Parenthesis, sig, cs);
    tokens::op(&mut body, "->", cs);
    body.extend(output);
    tokens::group(&mut body, Delimiter::Brace, call, cs);
    tokens::group(out, Delimiter::Brace, body, cs);
}

fn spread_method(m: &Model, builder: &Ident, required: &[usize], marker: bool, body: &mut Tokens) {
    let cs = Span::call_site();
    let props_arg = Ident::new("props", Span::mixed_site());
    inline(body);
    body.extend(m.vis.iter().cloned());
    tokens::ident(body, "fn", cs);
    tokens::ident(body, "spread", cs);
    let mut sig = Vec::new();
    tokens::ident(&mut sig, "self", cs);
    tokens::op(&mut sig, ",", cs);
    sig.push(props_arg.clone().into());
    tokens::op(&mut sig, ":", cs);
    type_path(&mut sig, &m.props, m.generics.args.iter().cloned());
    tokens::group(body, Delimiter::Parenthesis, sig, cs);
    tokens::op(body, "->", cs);
    let states = required.iter().map(|&k| set_state(&m.fields[k].ty));
    type_path(body, builder, m.generics.args.iter().cloned().chain(states));
    let mut init = Vec::new();
    for (k, f) in m.fields.iter().enumerate() {
        init.push(f.name.clone().into());
        tokens::op(&mut init, ":", cs);
        let mut field = vec![props_arg.clone().into()];
        tokens::op(&mut field, ".", cs);
        field.push(f.name.clone().into());
        if required.contains(&k) {
            tokens::op(&mut field, ",", cs);
        } else {
            tokens::option(&mut init, "Some", cs);
        }
        tokens::group(&mut init, Delimiter::Parenthesis, field, cs);
        tokens::op(&mut init, ",", cs);
    }
    if marker {
        tokens::ident(&mut init, "__marker", cs);
        tokens::op(&mut init, ":", cs);
        for seg in ["core", "marker", "PhantomData"] {
            tokens::op(&mut init, "::", cs);
            tokens::ident(&mut init, seg, cs);
        }
        tokens::op(&mut init, ",", cs);
    }
    let mut fn_body = vec![builder.clone().into()];
    tokens::group(&mut fn_body, Delimiter::Brace, init, cs);
    tokens::group(body, Delimiter::Brace, fn_body, cs);
}

/// `fn __get(self) -> T`
fn get_signature(out: &mut Tokens) {
    let cs = Span::call_site();
    tokens::ident(out, "fn", cs);
    tokens::ident(out, "__get", cs);
    tokens::group(out, Delimiter::Parenthesis, one(Ident::new("self", cs)), cs);
    tokens::op(out, "->", cs);
    tokens::ident(out, "T", cs);
}

fn comma(span: Span) -> TokenTree {
    let mut p = proc_macro::Punct::new(',', proc_macro::Spacing::Alone);
    p.set_span(span);
    p.into()
}
