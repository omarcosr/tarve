//! TextMate scope names mapped to highlight kinds: the longest matching prefix wins.

use crate::HighlightKind;

const SCOPE_PREFIXES: &[(&str, HighlightKind)] = &[
    ("entity.other.attribute-name", HighlightKind::Attribute),
    ("support.type.property-name", HighlightKind::Property),
    ("constant.character.escape", HighlightKind::Escape),
    ("entity.name.function.macro", HighlightKind::Macro),
    ("constant.language.boolean", HighlightKind::Boolean),
    ("entity.name.constructor", HighlightKind::Constructor),
    ("meta.object-literal.key", HighlightKind::Property),
    ("support.function.builtin", HighlightKind::FunctionBuiltin),
    ("variable.other.property", HighlightKind::Property),
    ("variable.other.constant", HighlightKind::Constant),
    ("support.class.builtin", HighlightKind::TypeBuiltin),
    ("entity.name.interface", HighlightKind::Type),
    ("entity.name.namespace", HighlightKind::Type),
    ("entity.name.function", HighlightKind::Function),
    ("variable.other.member", HighlightKind::Property),
    ("string.interpolated", HighlightKind::StringSpecial),
    ("constant.character", HighlightKind::Escape),
    ("variable.parameter", HighlightKind::Parameter),
    ("constant.language", HighlightKind::Boolean),
    ("entity.name.struct", HighlightKind::Type),
    ("variable.language", HighlightKind::VariableSpecial),
    ("constant.numeric", HighlightKind::Number),
    ("entity.name.class", HighlightKind::Type),
    ("entity.name.label", HighlightKind::Label),
    ("entity.name.macro", HighlightKind::Macro),
    ("entity.name.trait", HighlightKind::Type),
    ("keyword.operator", HighlightKind::Operator),
    ("meta.mapping.key", HighlightKind::Property),
    ("storage.modifier", HighlightKind::Keyword),
    ("string.quoted.other", HighlightKind::StringSpecial),
    ("support.constant", HighlightKind::Constant),
    ("support.function", HighlightKind::FunctionBuiltin),
    ("constant.other", HighlightKind::Constant),
    ("entity.name.enum", HighlightKind::Type),
    ("entity.name.tag", HighlightKind::Tag),
    ("entity.name.type", HighlightKind::Type),
    ("keyword.control", HighlightKind::Keyword),
    ("string.unquoted", HighlightKind::StringSpecial),
    ("meta.embedded", HighlightKind::Embedded),
    ("string.escape", HighlightKind::Escape),
    ("string.regexp", HighlightKind::StringSpecial),
    ("support.class", HighlightKind::TypeBuiltin),
    ("support.macro", HighlightKind::Macro),
    ("storage.type", HighlightKind::Keyword),
    ("support.type", HighlightKind::TypeBuiltin),
    ("punctuation", HighlightKind::Punctuation),
    ("variable", HighlightKind::Variable),
    ("function", HighlightKind::Function),
    ("operator", HighlightKind::Operator),
    ("property", HighlightKind::Property),
    ("constant", HighlightKind::Constant),
    ("keyword", HighlightKind::Keyword),
    ("storage", HighlightKind::Keyword),
    ("boolean", HighlightKind::Boolean),
    ("comment", HighlightKind::Comment),
    ("invalid", HighlightKind::Invalid),
    ("string", HighlightKind::String),
    ("markup", HighlightKind::Embedded),
    ("number", HighlightKind::Number),
    ("label", HighlightKind::Label),
    ("type", HighlightKind::Type),
];

fn scope_matches(name: &str, prefix: &str) -> bool {
    name == prefix
        || (name.len() > prefix.len()
            && name.starts_with(prefix)
            && name.as_bytes()[prefix.len()] == b'.')
}

pub(crate) fn kind_for_scope_name(name: &str) -> Option<HighlightKind> {
    SCOPE_PREFIXES
        .iter()
        .find(|(prefix, _)| scope_matches(name, prefix))
        .map(|(_, kind)| *kind)
}
