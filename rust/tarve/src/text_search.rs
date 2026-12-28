//! Finding a query in text (packages/core/src/text-search.ts): `find_ranges` for text an app holds,
//! and a `TextSearchController` stepping through the matches native marks with `highlight`.
use crate::event::Highlight;
use std::cell::RefCell;
use std::rc::Rc;
use tarve_native::host::{TextHighlight, TextHighlightRange};

/// What `find_ranges` looks for (text-search.ts `FindRangesOptions`).
#[derive(Clone, Copy, Debug, Default)]
pub struct FindRangesOptions<'a> {
    pub text: &'a str,
    pub query: &'a str,
    pub case_sensitive: bool,
    /// Only matches that are whole words (no letter, number or `_` on either side).
    pub whole_word: bool,
}

const MAX_QUERY: usize = 4096;
const MAX_RANGES: usize = 50_000;

fn is_word(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric() || c == '_'
}

/// `c` as a case-insensitive match compares it: its lowercase when that is one character.
fn folded(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(single), None) => single,
        _ => c,
    }
}

/// The matches of `query` in `text`, left to right and not overlapping, as UTF-16 offsets (the
/// native highlight protocol's): none for an empty query or one longer than 4096 UTF-16 units, at
/// most 50,000. Without `case_sensitive`, characters compare by their lowercase.
pub fn find_ranges(options: FindRangesOptions) -> Vec<TextHighlightRange> {
    let FindRangesOptions {
        text,
        query,
        case_sensitive,
        whole_word,
    } = options;
    if query.is_empty() || query.encode_utf16().count() > MAX_QUERY {
        return Vec::new();
    }
    let fold = |c: char| if case_sensitive { c } else { folded(c) };
    let wanted: Vec<char> = query.chars().map(fold).collect();
    let chars: Vec<(usize, char)> = text
        .chars()
        .scan(0, |offset, c| {
            let at = *offset;
            *offset += c.len_utf16();
            Some((at, c))
        })
        .collect();
    let end_of = |index: usize| {
        chars
            .get(index)
            .map_or_else(|| text.encode_utf16().count(), |(offset, _)| *offset)
    };
    let mut ranges = Vec::new();
    let mut at = 0;
    while at + wanted.len() <= chars.len() {
        let matches = chars[at..at + wanted.len()]
            .iter()
            .zip(&wanted)
            .all(|((_, c), wanted)| fold(*c) == *wanted);
        if !matches {
            at += 1;
            continue;
        }
        let after = at + wanted.len();
        let bounded = !whole_word
            || (!(at > 0 && is_word(chars[at - 1].1))
                && !chars.get(after).is_some_and(|(_, c)| is_word(*c)));
        if bounded {
            ranges.push(TextHighlightRange {
                start: chars[at].0,
                end: end_of(after),
            });
            if ranges.len() == MAX_RANGES {
                break;
            }
        }
        at = after;
    }
    ranges
}

/// What a search marks (text-search.ts `TextSearchOptions`): the query and how it matches, and
/// the colours of the marks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextSearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub color: Option<String>,
    pub active_color: Option<String>,
}

/// What to give the searched element now (text-search.ts `TextSearchSnapshot`): its `highlight`
/// (`None` without a query; its `onHighlight` goes to `TextSearchController::on_highlight`), how
/// many matches native found and which one is active.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSearchSnapshot {
    pub highlight: Option<TextHighlight>,
    pub total: usize,
    pub active: usize,
}

#[derive(Default)]
struct SearchState {
    options: TextSearchOptions,
    reported: usize,
    requested: usize,
    listeners: Vec<(u64, Rc<dyn Fn()>)>,
    next_listener: u64,
}

impl SearchState {
    fn total(&self) -> usize {
        if self.options.query.is_empty() {
            0
        } else {
            self.reported
        }
    }

    fn active(&self) -> usize {
        match self.total() {
            0 => 0,
            total => self.requested.min(total - 1),
        }
    }
}

/// Steps through the matches native marks on an element with `highlight` (text-search.ts
/// `createTextSearchController`): give the element `snapshot(options).highlight` and send its
/// `onHighlight` to `on_highlight`; `next`, `previous` and `go_to` move the active match, and
/// `subscribe`'s listeners hear each change. Clones share the controller.
#[derive(Clone, Default)]
pub struct TextSearchController(Rc<RefCell<SearchState>>);

/// A new `TextSearchController`.
pub fn create_text_search_controller() -> TextSearchController {
    TextSearchController::default()
}

impl TextSearchController {
    fn emit(&self) {
        let listeners: Vec<Rc<dyn Fn()>> = self
            .0
            .borrow()
            .listeners
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect();
        for listener in listeners {
            listener();
        }
    }

    /// The highlight and counts for `options`; another query or way of matching starts over.
    pub fn snapshot(&self, options: TextSearchOptions) -> TextSearchSnapshot {
        let mut state = self.0.borrow_mut();
        let current = &state.options;
        if options.query != current.query
            || options.case_sensitive != current.case_sensitive
            || options.whole_word != current.whole_word
        {
            state.reported = 0;
            state.requested = 0;
        }
        state.options = options;
        let active = state.active();
        let options = &state.options;
        let highlight = (!options.query.is_empty()).then(|| TextHighlight {
            query: options.query.clone(),
            ranges: Vec::new(),
            active_index: Some(active),
            case_sensitive: options.case_sensitive,
            whole_word: options.whole_word,
            color: options.color.clone(),
            active_color: options.active_color.clone(),
        });
        TextSearchSnapshot {
            highlight,
            total: state.total(),
            active,
        }
    }

    /// The element's `onHighlight`: how many matches native found for the current search.
    pub fn on_highlight(&self, event: &Highlight) {
        {
            let mut state = self.0.borrow_mut();
            let options = &state.options;
            if event.query != options.query
                || event.case_sensitive != options.case_sensitive
                || event.whole_word != options.whole_word
            {
                return;
            }
            if event.match_count == state.reported {
                return;
            }
            state.reported = event.match_count;
        }
        self.emit();
    }

    /// The next match is active (after the last, the first).
    pub fn next(&self) {
        {
            let mut state = self.0.borrow_mut();
            let total = state.total();
            if total == 0 {
                return;
            }
            state.requested = (state.active() + 1) % total;
        }
        self.emit();
    }

    /// The match before is active (before the first, the last).
    pub fn previous(&self) {
        {
            let mut state = self.0.borrow_mut();
            let total = state.total();
            if total == 0 {
                return;
            }
            state.requested = (state.active() + total - 1) % total;
        }
        self.emit();
    }

    /// Match `index` is active; nothing for one out of range or already active.
    pub fn go_to(&self, index: usize) {
        {
            let mut state = self.0.borrow_mut();
            if index >= state.total() || index == state.active() {
                return;
            }
            state.requested = index;
        }
        self.emit();
    }

    /// Calls `listener` after each change; the function returned stops it.
    pub fn subscribe(&self, listener: impl Fn() + 'static) -> Box<dyn Fn()> {
        let id = {
            let mut state = self.0.borrow_mut();
            let id = state.next_listener;
            state.next_listener += 1;
            state.listeners.push((id, Rc::new(listener)));
            id
        };
        let state = Rc::downgrade(&self.0);
        Box::new(move || {
            if let Some(state) = state.upgrade() {
                state
                    .borrow_mut()
                    .listeners
                    .retain(|(known, _)| *known != id);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn ranges(
        text: &str,
        query: &str,
        case_sensitive: bool,
        whole_word: bool,
    ) -> Vec<(usize, usize)> {
        find_ranges(FindRangesOptions {
            text,
            query,
            case_sensitive,
            whole_word,
        })
        .into_iter()
        .map(|range| (range.start, range.end))
        .collect()
    }

    #[test]
    fn ranges_are_utf16_and_do_not_overlap() {
        assert_eq!(
            ranges("Tarve tarve TARVE", "tarve", false, false),
            [(0, 5), (6, 11), (12, 17)]
        );
        assert_eq!(ranges("Tarve tarve", "tarve", true, false), [(6, 11)]);
        assert_eq!(ranges("aaaa", "aa", false, false), [(0, 2), (2, 4)]);
        assert_eq!(
            ranges("😀 Ab", "ab", false, false),
            [(3, 5)],
            "an emoji is two UTF-16 units"
        );
        assert_eq!(ranges("x", "", false, false), []);
        assert_eq!(ranges("x", &"x".repeat(4097), false, false), []);
    }

    #[test]
    fn whole_words_have_no_word_character_beside_them() {
        assert_eq!(
            ranges("cat concat cat_ cat.", "cat", false, true),
            [(0, 3), (16, 19)]
        );
        assert_eq!(ranges("2cat cat2 cat", "cat", false, true), [(10, 13)]);
    }

    fn highlight(query: &str, match_count: usize) -> Highlight {
        Highlight {
            case_sensitive: false,
            id: String::new(),
            match_count,
            query: query.into(),
            whole_word: false,
        }
    }

    #[test]
    fn the_controller_steps_through_what_native_found() {
        let controller = create_text_search_controller();
        let heard = Rc::new(Cell::new(0));
        let counter = heard.clone();
        let stop = controller.subscribe(move || counter.set(counter.get() + 1));
        let search = || TextSearchOptions {
            query: "a".into(),
            ..TextSearchOptions::default()
        };
        assert_eq!(controller.snapshot(search()).total, 0);
        controller.on_highlight(&highlight("b", 3));
        assert_eq!(heard.get(), 0, "another query's count is not this search's");
        controller.on_highlight(&highlight("a", 3));
        assert_eq!(heard.get(), 1);
        controller.previous();
        let snapshot = controller.snapshot(search());
        assert_eq!(
            (snapshot.total, snapshot.active),
            (3, 2),
            "before the first is the last"
        );
        assert_eq!(
            snapshot
                .highlight
                .and_then(|highlight| highlight.active_index),
            Some(2)
        );
        controller.next();
        controller.go_to(1);
        controller.go_to(7);
        assert_eq!(controller.snapshot(search()).active, 1);
        assert_eq!(heard.get(), 4);
        stop();
        controller.next();
        assert_eq!(heard.get(), 4, "a listener stopped hears nothing");
        let other = controller.snapshot(TextSearchOptions {
            query: "other".into(),
            ..TextSearchOptions::default()
        });
        assert_eq!(
            (other.total, other.active),
            (0, 0),
            "another query starts over"
        );
        assert!(
            controller
                .snapshot(TextSearchOptions::default())
                .highlight
                .is_none()
        );
    }
}
