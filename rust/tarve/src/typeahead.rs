//! Type-ahead (typeahead.ts, WAI-ARIA APG): the item a typed string names, ignoring case and
//! diacritics, cycling through the items with one initial when it is typed over and over.
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A name as type-ahead compares it: lower case, its final ς as σ, without diacritics ("Émile" and
/// "emile" are the same).
pub fn fold_name(text: &str) -> String {
    let lower = text.to_lowercase();
    if lower.is_ascii() {
        return lower;
    }
    lower
        .chars()
        .map(|c| if c == 'ς' { 'σ' } else { c })
        .collect::<String>()
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .nfc()
        .collect()
}

/// `type_ahead_match` over whether item `index`'s name starts with a folded string (`fold_name`).
pub fn type_ahead_find(
    query: &str,
    count: usize,
    starts: impl Fn(usize, &str) -> bool,
    from: Option<usize>,
) -> Option<usize> {
    let folded = fold_name(query);
    let first = folded.chars().next()?;
    if count == 0 {
        return None;
    }
    let repeated = folded.chars().all(|c| c == first);
    let initial = first.to_string();
    let needle = if repeated {
        initial.as_str()
    } else {
        folded.as_str()
    };
    let start = match from {
        Some(from) if from < count => {
            if repeated {
                from + 1
            } else {
                from
            }
        }
        _ => 0,
    };
    (0..count)
        .map(|step| (start + step) % count)
        .find(|index| starts(*index, needle))
}

/// The item `query` names among `count` items whose names `label` gives (`None`: one focus cannot
/// reach), the next from `from` (the item with focus or the value) whose name starts with it,
/// wrapping past the end. One character, or one over and over, starts after `from`; a longer
/// string at `from`, so the item it named stays while it still names it.
pub fn type_ahead_match(
    query: &str,
    count: usize,
    label: impl Fn(usize) -> Option<String>,
    from: Option<usize>,
) -> Option<usize> {
    type_ahead_find(
        query,
        count,
        |index, needle| label(index).is_some_and(|name| fold_name(&name).starts_with(needle)),
        from,
    )
}
