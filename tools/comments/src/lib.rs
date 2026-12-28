//! Comment rules for the workspace, enforced by `cargo test`.
//!
//! - Doc comments: crate roots and public items.
//! - Plain comments: file headers, and directly above a `const` or `static`.

#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::HashSet;
use std::ops::Range;

use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, File, ImplItem, Item, ItemEnum, TraitItem, Variant, Visibility};

/// Returns the lines of `source` with a disallowed comment.
///
/// `root` is true for crate roots, which may have `//!` docs.
pub fn check(source: &str, root: bool) -> syn::Result<Vec<usize>> {
    let file = syn::parse_file(source)?;
    let mut rules = Rules {
        public: root,
        constants: HashSet::new(),
        lines: Vec::new(),
    };
    rules.visit_file(&file);

    let mut tokens = Vec::new();
    ranges(source.parse()?, &mut tokens);
    tokens.push(source.len()..source.len());
    let mut end = 0;
    for token in tokens {
        let gap = source.get(end..token.start).unwrap_or_default();
        let own_line = gap
            .trim_start_matches([' ', '\t'])
            .starts_with(['\r', '\n']);
        let allowed = end == 0 || own_line && rules.constants.contains(&token.start);
        if !gap.trim().is_empty() && !allowed {
            let at = end + gap.len() - gap.trim_start().len();
            rules.lines.push(source[..at].matches('\n').count() + 1);
        }
        end = end.max(token.end);
    }
    rules.lines.sort_unstable();
    rules.lines.dedup();
    Ok(rules.lines)
}

fn ranges(stream: TokenStream, out: &mut Vec<Range<usize>>) {
    for token in stream {
        match token {
            TokenTree::Group(g) => {
                out.push(g.span_open().byte_range());
                ranges(g.stream(), out);
                out.push(g.span_close().byte_range());
            }
            other => out.push(other.span().byte_range()),
        }
    }
}

struct Rules {
    public: bool,
    constants: HashSet<usize>,
    lines: Vec<usize>,
}

impl Rules {
    fn within(&mut self, public: bool, visit: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.public, public);
        visit(self);
        self.public = outer;
    }

    fn constant(&mut self, item: &impl Spanned) {
        self.constants.insert(item.span().byte_range().start);
    }
}

fn is_public(v: &Visibility) -> bool {
    matches!(v, Visibility::Public(_))
}

impl<'a> Visit<'a> for Rules {
    fn visit_file(&mut self, file: &'a File) {
        for a in &file.attrs {
            self.visit_attribute(a);
        }
        for i in &file.items {
            self.visit_item(i);
        }
    }

    fn visit_attribute(&mut self, a: &'a Attribute) {
        if a.path().is_ident("doc") && !self.public {
            self.lines.push(a.span().start().line);
        }
    }

    fn visit_item(&mut self, item: &'a Item) {
        let public = match item {
            Item::Const(i) => {
                self.constant(i);
                is_public(&i.vis)
            }
            Item::Static(i) => {
                self.constant(i);
                is_public(&i.vis)
            }
            Item::Enum(i) => is_public(&i.vis),
            Item::Fn(i) => is_public(&i.vis),
            Item::Mod(i) => is_public(&i.vis),
            Item::Struct(i) => is_public(&i.vis),
            Item::Trait(i) => is_public(&i.vis),
            Item::Type(i) => is_public(&i.vis),
            Item::Union(i) => is_public(&i.vis),
            Item::Use(i) => is_public(&i.vis),
            _ => false,
        };
        self.within(public, |r| visit::visit_item(r, item));
    }

    fn visit_item_enum(&mut self, item: &'a ItemEnum) {
        for a in &item.attrs {
            self.visit_attribute(a);
        }
        for v in &item.variants {
            self.visit_variant(v);
        }
    }

    fn visit_variant(&mut self, v: &'a Variant) {
        for a in v.attrs.iter().chain(v.fields.iter().flat_map(|f| &f.attrs)) {
            self.visit_attribute(a);
        }
    }

    fn visit_field(&mut self, f: &'a syn::Field) {
        let public = self.public && is_public(&f.vis);
        self.within(public, |r| visit::visit_field(r, f));
    }

    fn visit_impl_item(&mut self, item: &'a ImplItem) {
        let public = match item {
            ImplItem::Const(i) => {
                self.constant(i);
                is_public(&i.vis)
            }
            ImplItem::Fn(i) => is_public(&i.vis),
            ImplItem::Type(i) => is_public(&i.vis),
            _ => false,
        };
        self.within(public, |r| visit::visit_impl_item(r, item));
    }

    fn visit_trait_item(&mut self, item: &'a TraitItem) {
        if let TraitItem::Const(i) = item {
            self.constant(i);
        }
        visit::visit_trait_item(self, item);
    }

    fn visit_block(&mut self, block: &'a syn::Block) {
        self.within(false, |r| visit::visit_block(r, block));
    }
}

#[cfg(test)]
mod workspace;

#[cfg(test)]
mod tests {
    use super::check;

    fn lines(source: &str) -> Vec<usize> {
        check(source, false).unwrap()
    }

    #[test]
    fn docs_on_public_items() {
        assert!(check("//! Crate.\n/// A.\npub fn a() {}", true)
            .unwrap()
            .is_empty());
        assert!(lines("/// A.\npub enum A {\n/// B.\nB {\n/// C.\nc: u8 } }").is_empty());
        assert!(lines("/// A.\npub trait A {\n/// B.\nfn b();\n}").is_empty());
        assert!(lines("impl A {\n/// B.\npub fn b() {}\n}").is_empty());
    }

    #[test]
    fn docs_on_internal_items() {
        assert_eq!(lines("//! Module.\nfn a() {}"), [1]);
        assert_eq!(lines("/// A.\npub(crate) fn a() {}"), [1]);
        assert_eq!(lines("enum A {\n/// B.\nB }"), [2]);
        assert_eq!(lines("pub struct A {\n/// B.\nb: u8 }"), [2]);
        assert_eq!(lines("impl A {\n/// B.\nfn b() {}\n}"), [2]);
        assert_eq!(lines("pub fn a() {\n/// B.\nfn b() {}\n}"), [2]);
    }

    #[test]
    fn plain_comments() {
        assert!(lines("// Header.\n\nuse a::b;").is_empty());
        assert!(lines("use a::b;\n// RFC 1.\npub(crate) const A: u8 = 1;").is_empty());
        assert!(lines("fn a() {\n// RFC 1.\nconst A: u8 = 1;\n}").is_empty());
        assert!(lines("fn a() { b(\"https://c\"); }").is_empty());
        assert_eq!(lines("use a::b;\n// A.\nfn a() {}"), [2]);
        assert_eq!(lines("use a::b;\n// A.\nconst fn a() {}"), [2]);
        assert_eq!(lines("fn a() {\nb(); // B.\nconst A: u8 = 1;\n}"), [2]);
        assert_eq!(lines("fn a() {}\n/* A. */"), [2]);
        assert_eq!(lines("fn a() {\nmatch b {\n// C.\n_ => {}\n}\n}"), [3]);
    }
}
