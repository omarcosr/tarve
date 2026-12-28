//! `Style` against tarve_native's `NodeStyle` (native/src/protocol.rs: an `Arc<Value>` with a
//! 128-bit key filter), for what the core does with a style: read keys every frame (most of them
//! absent), clone and compare shared styles, write a key per animation frame, merge, intern, and
//! build one from the protocol's JSON. `NodeStyle` is copied here as it is (tarve_native is not a
//! dependency). Then `Style`'s own costs: interning, `resolve_theme_style`.
//!
//!   cargo bench -p tarve-style --features json --bench style
//!
//! With `absent [rounds]` it times the absent-key loop alone, in many alternating rounds, by the
//! cycles the thread itself ran (Windows `QueryThreadCycleTime`; wall time elsewhere), so that
//! other load on the machine does not count:
//!
//!   cargo bench -p tarve-style --features json --bench style -- absent 400
//!
//! With `only <text>`, only the rows whose name holds `text` run.
#![allow(clippy::print_stdout, reason = "the bench prints its table")]
use serde_json::Value;
use std::borrow::Cow;
use std::hint::black_box;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tarve_style::theme::{LIGHT_THEME, resolve_theme_style};
use tarve_style::{Style, StyleInterner, StyleKey, StyleValue, css};

/// native/src/protocol.rs `NodeStyle`, its filter and `get_key`.
#[derive(Clone)]
struct NodeStyle(Arc<Value>, u128);

fn style_bits(value: &Value) -> u128 {
    value.as_object().map_or(0, |map| {
        map.keys()
            .fold(0, |bits, key| bits | tarve_style::schema::key_bits(key))
    })
}

/// native/src/protocol/style_validation.rs `hash_value`.
fn hash_value(value: &Value, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    match value {
        Value::Null => 0u8.hash(hasher),
        Value::Bool(value) => (1u8, value).hash(hasher),
        Value::Number(value) => (2u8, value.as_f64().unwrap_or(f64::NAN).to_bits()).hash(hasher),
        Value::String(value) => (3u8, value).hash(hasher),
        Value::Array(values) => {
            (4u8, values.len()).hash(hasher);
            for value in values {
                hash_value(value, hasher);
            }
        }
        Value::Object(map) => {
            (5u8, map.len()).hash(hasher);
            for (key, value) in map {
                key.hash(hasher);
                hash_value(value, hasher);
            }
        }
    }
}

type Interned = std::collections::HashMap<u64, (std::sync::Weak<Value>, u128)>;

static STYLES: Mutex<Option<Interned>> = Mutex::new(None);

impl NodeStyle {
    /// `new`'s lookup alone, for a value it holds already: the hash, the lock, the table and the
    /// comparison, without the `Value` that `new` takes by value.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the lock scope as native has it"
    )]
    fn interned(value: &Value) -> Option<Self> {
        let hash = {
            let mut hasher = std::hash::DefaultHasher::new();
            hash_value(value, &mut hasher);
            std::hash::Hasher::finish(&hasher)
        };
        let guard = STYLES.lock().unwrap();
        let (shared, bits) = guard
            .as_ref()?
            .get(&hash)
            .and_then(|(style, bits)| Some((style.upgrade()?, *bits)))?;
        (*shared == *value).then_some(NodeStyle(shared, bits))
    }

    /// native/src/protocol/style_table.rs `intern_style` (its sweep left out): equal styles share
    /// one allocation.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the lock scope as native has it"
    )]
    fn new(value: Value) -> Self {
        if !value.as_object().is_some_and(|map| !map.is_empty()) {
            return NodeStyle(Arc::new(value), 0);
        }
        let hash = {
            let mut hasher = std::hash::DefaultHasher::new();
            hash_value(&value, &mut hasher);
            std::hash::Hasher::finish(&hasher)
        };
        let mut guard = STYLES.lock().unwrap();
        let styles = guard.get_or_insert_with(Interned::new);
        if let Some((shared, bits)) = styles
            .get(&hash)
            .and_then(|(style, bits)| Some((style.upgrade()?, *bits)))
            && *shared == value
        {
            return NodeStyle(shared, bits);
        }
        let bits = style_bits(&value);
        let shared = Arc::new(value);
        styles.insert(hash, (Arc::downgrade(&shared), bits));
        NodeStyle(shared, bits)
    }

    /// `new` without the interner, for styles built apart from documents.
    fn unshared(value: Value) -> Self {
        let bits = style_bits(&value);
        NodeStyle(Arc::new(value), bits)
    }

    /// `get`, by a name (what `style["…"]` and most call sites use): the filter bits hashed from it.
    #[inline]
    fn get(&self, key: &str) -> Option<&Value> {
        let bits = tarve_style::schema::key_bits(key);
        if self.1 & bits != bits {
            return None;
        }
        self.0.get(key)
    }

    #[inline]
    fn get_key(&self, key: StyleKey) -> Option<&Value> {
        let bits = key.bits();
        if self.1 & bits != bits {
            return None;
        }
        self.0.get(key.name())
    }

    fn set_keys(&mut self, values: impl IntoIterator<Item = (Cow<'static, str>, Value)>) {
        let style = Arc::make_mut(&mut self.0);
        let Value::Object(map) = style else { return };
        for (key, value) in values {
            if let Some(slot) = map.get_mut(key.as_ref()) {
                *slot = value;
                continue;
            }
            self.1 |= tarve_style::schema::key_bits(&key);
            map.insert(key.into_owned(), value);
        }
    }
    /// What a merge is on today's form: the map copied, the other's keys over it, the filter rebuilt.
    fn merge(&self, over: &NodeStyle) -> NodeStyle {
        let mut map = self.0.as_object().cloned().unwrap_or_default();
        if let Some(over) = over.0.as_object() {
            for (key, value) in over {
                map.insert(key.clone(), value.clone());
            }
        }
        NodeStyle::unshared(Value::Object(map))
    }
}

impl PartialEq for NodeStyle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

/// A button's style as the reconciler sends it.
const BUTTON: &str = r##"{"display":"flex","direction":"row","align":"center","justify":"center","gap":8,
"padding":{"top":8,"right":16,"bottom":8,"left":16},"radius":6,"background":"#18181b","foreground":"#fafafa",
"borderWidth":1,"borderColor":"#27272a","fontSize":14,"fontWeight":500,"cursor":"pointer",
"transition":{"background":{"duration":150,"easing":"easeOut"}},"hover":{"background":"#27272a"},
"focusVisible":{"outlineWidth":2,"outlineColor":"#a1a1aa","outlineOffset":2}}"##;

/// Values typed from objects and lists: shadows, a transform, corners, gradients.
const STRUCTURED: &str = r##"{"boxShadow":[{"x":0,"y":1,"blur":2,"color":"#0000001a"},{"x":0,"y":4,"blur":12,"spread":-2,"color":"var(--ring)"}],
"transform":{"xPercent":-50,"rotate":45,"scale":1.02},"radius":{"topLeft":8,"bottomRight":"50%"},
"background":{"type":"linear","angle":90,"stops":["#ff0000",{"color":"#0000ff","offset":0.5}]},
"backgroundLayers":[{"type":"radial","shape":"circle","at":{"x":0.5,"y":"10px"},"stops":["#ffffff","#000000"]},"#18181b"]}"##;

const OVERLAY: &str =
    r##"{"background":"#dc2626","opacity":0.9,"hover":{"background":"#b91c1c"}}"##;

const CSS: &str = "display: flex; align-items: center; justify-content: center; gap: 8px; padding: 8px 16px; \
    border-radius: 6px; background: #18181b; color: #fafafa; border: 1px solid #27272a; font-size: 14px; \
    font-weight: 500; cursor: pointer; transition: background 150ms ease-out";

/// The cycles this thread has run (`QueryThreadCycleTime`): time the scheduler gave other threads
/// does not count.
#[cfg(windows)]
fn thread_cycles() -> Option<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0u64;
    // SAFETY: the pseudo handle of the current thread, and a u64 the call writes.
    let done = unsafe { QueryThreadCycleTime(GetCurrentThread(), &raw mut cycles) };
    (done != 0).then_some(cycles)
}

#[cfg(not(windows))]
fn thread_cycles() -> Option<u64> {
    None
}

/// Thread cycles (or ns, without a cycle count) per call of one round of `run`.
fn cycles_per_call(iterations: u64, run: &mut impl FnMut()) -> f64 {
    let (cycles, start) = (thread_cycles(), Instant::now());
    for _ in 0..iterations {
        run();
    }
    match (cycles, thread_cycles()) {
        (Some(before), Some(after)) => (after - before) as f64 / iterations as f64,
        _ => start.elapsed().as_nanos() as f64 / iterations as f64,
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The absent-key loop of the table alone: `rounds` rounds of each, taking turns (and turns at going
/// first), by thread cycles; the medians, the best, and the median of the rounds' ratios.
fn absent_rounds(node: &NodeStyle, style: &Style, keys: &[StyleKey], rounds: usize) {
    let found_node = |node: &NodeStyle, keys: &[StyleKey]| {
        keys.iter()
            .filter(|key| node.get_key(**key).is_some())
            .count()
    };
    let found_style = |style: &Style, keys: &[StyleKey]| {
        keys.iter().filter(|key| style.get(**key).is_some()).count()
    };
    let mut old = || {
        black_box(found_node(black_box(node), black_box(keys)));
    };
    let mut new = || {
        black_box(found_style(black_box(style), black_box(keys)));
    };
    const ITERATIONS: u64 = 20_000;
    cycles_per_call(ITERATIONS, &mut old);
    cycles_per_call(ITERATIONS, &mut new);
    let (mut olds, mut news, mut ratios) = (Vec::new(), Vec::new(), Vec::new());
    for turn in 0..rounds {
        let (o, n) = if turn % 2 == 0 {
            let o = cycles_per_call(ITERATIONS, &mut old);
            (o, cycles_per_call(ITERATIONS, &mut new))
        } else {
            let n = cycles_per_call(ITERATIONS, &mut new);
            (cycles_per_call(ITERATIONS, &mut old), n)
        };
        olds.push(o);
        news.push(n);
        ratios.push(o / n);
    }
    let unit = if thread_cycles().is_some() {
        "thread cycles"
    } else {
        "ns"
    };
    let (best_old, best_new) = (
        olds.iter().copied().fold(f64::INFINITY, f64::min),
        news.iter().copied().fold(f64::INFINITY, f64::min),
    );
    println!(
        "absent keys the filter rules out ({} keys), {rounds} alternating rounds of {ITERATIONS} calls, {unit} per call:",
        keys.len()
    );
    println!(
        "  NodeStyle median {:.1}, best {best_old:.1}",
        median(&mut olds)
    );
    println!(
        "  Style     median {:.1}, best {best_new:.1}",
        median(&mut news)
    );
    let slower = ratios.iter().filter(|ratio| **ratio < 1.0).count();
    println!(
        "  NodeStyle/Style: median of the rounds' ratios {:.3}x, best/best {:.3}x; Style slower in {slower} of {rounds} rounds",
        median(&mut ratios),
        best_old / best_new
    );
}

/// ns per call of one round of `run`.
fn round(iterations: u64, run: &mut impl FnMut()) -> f64 {
    let start = Instant::now();
    for _ in 0..iterations {
        run();
    }
    start.elapsed().as_nanos() as f64 / iterations as f64
}

/// The rows to run: those whose name holds the text after `only` (every row without it).
fn wanted(name: &str) -> bool {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|arg| arg == "only")
        .and_then(|at| args.get(at + 1))
        .is_none_or(|text| name.contains(text.as_str()))
}

/// The best of 16 rounds each, the two taking turns (and turns at going first) so that load on the
/// machine hits both alike.
fn row(name: &str, iterations: u64, mut old: impl FnMut(), mut new: impl FnMut()) {
    if !wanted(name) {
        return;
    }
    round(iterations / 4, &mut old);
    round(iterations / 4, &mut new);
    let (mut best_old, mut best_new) = (f64::INFINITY, f64::INFINITY);
    for turn in 0..16 {
        if turn % 2 == 0 {
            best_old = best_old.min(round(iterations, &mut old));
            best_new = best_new.min(round(iterations, &mut new));
        } else {
            best_new = best_new.min(round(iterations, &mut new));
            best_old = best_old.min(round(iterations, &mut old));
        }
    }
    println!(
        "{name:<46} {best_old:>10.2} {best_new:>10.2} {:>8.2}x",
        best_old / best_new
    );
}

fn main() {
    let json: Value = serde_json::from_str(BUTTON).unwrap();
    let overlay_json: Value = serde_json::from_str(OVERLAY).unwrap();
    let node = NodeStyle::new(json.clone());
    let style = Style::from_json(&json).unwrap();
    let node_overlay = NodeStyle::new(overlay_json.clone());
    let style_overlay = Style::from_json(&overlay_json).unwrap();
    let node_twin = NodeStyle::unshared(json.clone());
    let style_twin = Style::from_json(&json).unwrap();
    assert!(
        node == node_twin
            && style == style_twin
            && !Arc::ptr_eq(&node.0, &node_twin.0)
            && !Style::ptr_eq(&style, &style_twin)
    );
    // Absent keys the filter lets through cost `NodeStyle` a map search.
    let absent: Vec<StyleKey> = StyleKey::all()
        .filter(|key| node.get_key(*key).is_none())
        .collect();
    let (through, ruled_out): (Vec<StyleKey>, Vec<StyleKey>) = absent
        .iter()
        .partition(|key| node.1 & key.bits() == key.bits());
    let args: Vec<String> = std::env::args().collect();
    if let Some(at) = args.iter().position(|arg| arg == "absent") {
        let rounds = args
            .get(at + 1)
            .and_then(|rounds| rounds.parse().ok())
            .unwrap_or(400);
        absent_rounds(&node, &style, &ruled_out, rounds);
        return;
    }

    println!(
        "sizes: NodeStyle {} B, Style {} B, StyleValue {} B; {} keys in the style, {} absent keys the filter lets through of {}",
        size_of::<NodeStyle>(),
        size_of::<Style>(),
        size_of::<StyleValue>(),
        style.len(),
        through.len(),
        absent.len()
    );
    println!(
        "{:<46} {:>10} {:>10} {:>9}",
        "operation (ns per call)", "NodeStyle", "Style", "speedup"
    );
    const N: u64 = 2_000_000;
    row(
        "get, present key (padding)",
        N,
        || {
            black_box(node.get_key(black_box(StyleKey::Padding)));
        },
        || {
            black_box(style.get(black_box(StyleKey::Padding)));
        },
    );
    row(
        "get, absent key (glass)",
        N,
        || {
            black_box(node.get_key(black_box(StyleKey::Glass)));
        },
        || {
            black_box(style.get(black_box(StyleKey::Glass)));
        },
    );
    // Many keys of one style in a row, as a layout or paint pass reads them: the keys come from
    // memory the compiler cannot see through, and the pass counts what it found.
    let found_node = |node: &NodeStyle, keys: &[StyleKey]| {
        keys.iter()
            .filter(|key| node.get_key(**key).is_some())
            .count()
    };
    let found_style = |style: &Style, keys: &[StyleKey]| {
        keys.iter().filter(|key| style.get(**key).is_some()).count()
    };
    let every: Vec<StyleKey> = StyleKey::all().collect();
    row(
        &format!(
            "get, absent keys the filter rules out ({})",
            ruled_out.len()
        ),
        N / 100,
        || {
            black_box(found_node(black_box(&node), black_box(&ruled_out)));
        },
        || {
            black_box(found_style(black_box(&style), black_box(&ruled_out)));
        },
    );
    row(
        &format!(
            "get, absent keys the filter lets through ({})",
            through.len()
        ),
        N / 10,
        || {
            black_box(found_node(black_box(&node), black_box(&through)));
        },
        || {
            black_box(found_style(black_box(&style), black_box(&through)));
        },
    );
    row(
        &format!(
            "get by name (style[\"…\"]), absent, ruled out ({})",
            ruled_out.len()
        ),
        N / 100,
        || {
            black_box(
                black_box(&ruled_out)
                    .iter()
                    .filter(|key| node.get(key.name()).is_some())
                    .count(),
            );
        },
        || {
            black_box(found_style(black_box(&style), black_box(&ruled_out)));
        },
    );
    row(
        "get, every schema key (202)",
        N / 100,
        || {
            black_box(found_node(black_box(&node), black_box(&every)));
        },
        || {
            black_box(found_style(black_box(&style), black_box(&every)));
        },
    );
    row(
        "clone + drop",
        N,
        || {
            black_box(black_box(&node).clone());
        },
        || {
            black_box(black_box(&style).clone());
        },
    );
    row(
        "eq, same allocation",
        N,
        || {
            black_box(black_box(&node) == black_box(&node.clone()));
        },
        || {
            black_box(black_box(&style) == black_box(&style.clone()));
        },
    );
    row(
        "eq, equal styles apart",
        N / 10,
        || {
            black_box(black_box(&node) == black_box(&node_twin));
        },
        || {
            black_box(black_box(&style) == black_box(&style_twin));
        },
    );
    row(
        "eq, different styles",
        N,
        || {
            black_box(black_box(&node) == black_box(&node_overlay));
        },
        || {
            black_box(black_box(&style) == black_box(&style_overlay));
        },
    );
    let mut node_moving = NodeStyle::unshared(json.clone());
    let mut style_moving = Style::from_json(&json).unwrap();
    let (mut x, mut y) = (0.0, 0.0);
    row(
        "motion write, key present (one per frame)",
        N / 10,
        || {
            x += 1.0;
            node_moving.set_keys([(Cow::Borrowed("fontSize"), Value::from(black_box(x)))]);
        },
        || {
            y += 1.0;
            style_moving.set(StyleKey::FontSize, StyleValue::Number(black_box(y)));
        },
    );
    row(
        "merge (3 keys over 17)",
        N / 20,
        || {
            black_box(black_box(&node).merge(black_box(&node_overlay)));
        },
        || {
            black_box(black_box(&style).merge(black_box(&style_overlay)));
        },
    );
    row(
        "build from protocol JSON text (interned)",
        N / 50,
        || {
            black_box(NodeStyle::new(
                serde_json::from_str(black_box(BUTTON)).unwrap(),
            ));
        },
        || {
            black_box(Style::from_json_str(black_box(BUTTON)).unwrap());
        },
    );
    row(
        "build from protocol JSON text (not interned)",
        N / 50,
        || {
            black_box(NodeStyle::unshared(
                serde_json::from_str(black_box(BUTTON)).unwrap(),
            ));
        },
        || {
            black_box(Style::from_json_str(black_box(BUTTON)).unwrap());
        },
    );
    row(
        "build from structured JSON text (not interned)",
        N / 50,
        || {
            black_box(NodeStyle::unshared(
                serde_json::from_str(black_box(STRUCTURED)).unwrap(),
            ));
        },
        || {
            black_box(Style::from_json_str(black_box(STRUCTURED)).unwrap());
        },
    );
    row(
        "build from a parsed JSON Value (interned)",
        N / 50,
        || {
            black_box(NodeStyle::new(black_box(&json).clone()));
        },
        || {
            black_box(Style::from_json(black_box(&json)).unwrap());
        },
    );
    row(
        "build from a parsed JSON Value (not interned)",
        N / 50,
        || {
            black_box(NodeStyle::unshared(black_box(&json).clone()));
        },
        || {
            black_box(Style::from_json(black_box(&json)).unwrap());
        },
    );
    // Both behind a lock, as native's table is: an equal style built apart comes back shared.
    let interner = Mutex::new(StyleInterner::new());
    assert!(Style::ptr_eq(
        &interner.lock().unwrap().intern(style.clone()),
        &style
    ));
    assert!(NodeStyle::interned(&json).is_some_and(|found| Arc::ptr_eq(&found.0, &node.0)));
    row(
        "intern, hit (an equal style built apart)",
        N / 20,
        || {
            black_box(NodeStyle::interned(black_box(&json)));
        },
        || {
            black_box(
                interner
                    .lock()
                    .unwrap()
                    .intern(black_box(&style_twin).clone()),
            );
        },
    );
    let fresh: Vec<Style> = (0..1000)
        .map(|at| style_twin.clone().with(StyleKey::Order, at))
        .collect();
    alone(
        "intern, miss (held, then cleared)",
        N / 2000,
        fresh.len(),
        || {
            let mut interner = interner.lock().unwrap();
            for style in &fresh {
                black_box(interner.intern(style.clone()));
            }
            interner.clear();
        },
    );
    // `resolve_theme_style` on what the core sends: a style with nothing to resolve is the same pointer.
    let plain = css::parse_style("display: flex; gap: 8px; padding: 8px 16px; background: #18181b; font-family: Inter; grid-column: 1 / 3").unwrap();
    let themed = css::parse_style("background: var(--primary); color: var(--primary-foreground); border: 1px solid var(--border); box-shadow: 0 1px 2px var(--ring); padding: 8px").unwrap();
    let resolved = resolve_theme_style(&themed, &LIGHT_THEME);
    assert!(
        Style::ptr_eq(&resolve_theme_style(&plain, &LIGHT_THEME), &plain)
            && Style::ptr_eq(&resolve_theme_style(&resolved, &LIGHT_THEME), &resolved)
    );
    for (name, input) in [
        ("resolve_theme_style, no tokens (same pointer)", &plain),
        ("resolve_theme_style, resolved (same pointer)", &resolved),
        ("resolve_theme_style, tokens (resolves)", &themed),
    ] {
        alone(name, N / 50, 1, || {
            black_box(resolve_theme_style(black_box(input), &LIGHT_THEME));
        });
    }
    let names: Vec<&str> = StyleKey::all().map(StyleKey::name).collect();
    alone(
        "key from its JSON name (per name)",
        N / 100,
        names.len(),
        || {
            for name in &names {
                black_box(StyleKey::from_name(black_box(name)));
            }
        },
    );
    alone("parse CSS declarations (13, typed)", N / 50, 1, || {
        black_box(css::parse_style(black_box(CSS)).unwrap());
    });
}

/// A cost of `Style` alone: the best of 15 rounds, per each of the `per` operations a call does.
fn alone(name: &str, iterations: u64, per: usize, mut run: impl FnMut()) {
    if !wanted(name) {
        return;
    }
    let time = (0..15)
        .map(|_| round(iterations, &mut run))
        .fold(f64::INFINITY, f64::min)
        / per as f64;
    println!("{name:<46} {:>10} {time:>10.2}", "-");
}
