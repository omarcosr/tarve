//! Syntax highlighting for `<Code>`, `<Diff>` and Markdown code fences: syntect grammars
//! (two-face's extra set) mapped to Tarve's highlight kinds, with a document cache and resumable
//! parser checkpoints. Without the `highlight` feature (tarve_native's `syntax`) code renders plain.
// A library built without `highlight` leaves the parser-only helpers unreferenced.
#![cfg_attr(not(feature = "highlight"), allow(dead_code))]

use std::{
    hash::{Hash, Hasher},
    ops::Range,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};

use lru::LruCache;
#[cfg(feature = "highlight")]
mod scopes;
#[cfg(feature = "highlight")]
use scopes::kind_for_scope_name;
#[cfg(feature = "highlight")]
use syntect::{
    easy::ScopeRangeIterator,
    parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet},
};

pub const DEFAULT_MAX_SOURCE_BYTES: usize = 512 * 1024;
pub const DEFAULT_MAX_SPANS: usize = 200_000;
pub const MAX_CACHE_DOCUMENTS: usize = 96;
const MAX_CACHE_BYTES: usize = 24 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LanguageId {
    Rust,
    JavaScript,
    Jsx,
    TypeScript,
    Tsx,
    Python,
    Go,
    Json,
    Jsonc,
    Bash,
    Toml,
    Markdown,
    Html,
    Css,
    Yaml,
    C,
    Cpp,
    CSharp,
    Java,
    Kotlin,
    Swift,
    Sql,
    Xml,
    Dockerfile,
    PowerShell,
    Lua,
    Ruby,
    Php,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HighlightKind {
    Comment,
    Keyword,
    String,
    StringSpecial,
    Escape,
    Number,
    Boolean,
    Type,
    TypeBuiltin,
    Constructor,
    Function,
    FunctionBuiltin,
    Macro,
    Property,
    Constant,
    Variable,
    VariableSpecial,
    Parameter,
    Operator,
    Punctuation,
    Tag,
    Attribute,
    Label,
    Embedded,
    Invalid,
}

impl HighlightKind {
    fn precedence(self) -> u8 {
        match self {
            Self::Invalid => 100,
            Self::Escape => 95,
            Self::Macro => 90,
            Self::Property | Self::Attribute => 85,
            Self::FunctionBuiltin | Self::TypeBuiltin | Self::VariableSpecial => 80,
            Self::StringSpecial | Self::Constructor | Self::Parameter => 75,
            Self::Function | Self::Type | Self::Constant | Self::Tag | Self::Label => 70,
            Self::Comment | Self::Keyword | Self::String | Self::Number | Self::Boolean => 60,
            Self::Variable | Self::Operator => 50,
            Self::Punctuation | Self::Embedded => 40,
        }
    }

    #[inline]
    pub fn key(self) -> &'static str {
        match self {
            Self::Comment => "comment",
            Self::Keyword => "keyword",
            Self::String => "string",
            Self::StringSpecial => "stringSpecial",
            Self::Escape => "escape",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Type => "typeName",
            Self::TypeBuiltin => "typeBuiltin",
            Self::Constructor => "constructor",
            Self::Function => "function",
            Self::FunctionBuiltin => "functionBuiltin",
            Self::Macro => "macro",
            Self::Property => "property",
            Self::Constant => "constant",
            Self::Variable => "variable",
            Self::VariableSpecial => "variableSpecial",
            Self::Parameter => "parameter",
            Self::Operator => "operator",
            Self::Punctuation => "punctuation",
            Self::Tag => "tag",
            Self::Attribute => "attribute",
            Self::Label => "label",
            Self::Embedded => "embedded",
            Self::Invalid => "invalid",
        }
    }

    /// Every kind, in declaration order: `kind as usize` is its index.
    pub const ALL: [Self; 25] = [
        Self::Comment,
        Self::Keyword,
        Self::String,
        Self::StringSpecial,
        Self::Escape,
        Self::Number,
        Self::Boolean,
        Self::Type,
        Self::TypeBuiltin,
        Self::Constructor,
        Self::Function,
        Self::FunctionBuiltin,
        Self::Macro,
        Self::Property,
        Self::Constant,
        Self::Variable,
        Self::VariableSpecial,
        Self::Parameter,
        Self::Operator,
        Self::Punctuation,
        Self::Tag,
        Self::Attribute,
        Self::Label,
        Self::Embedded,
        Self::Invalid,
    ];

    /// The kind `key` names.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    pub range: Range<usize>,
    pub kind: HighlightKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightedDocument {
    pub language: LanguageId,
    pub lines: Vec<Vec<HighlightSpan>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    language: LanguageId,
    source_hash: u64,
    source_len: usize,
}

struct CachedDocument {
    retained_bytes: usize,
    document: Arc<HighlightedDocument>,
}

struct SyntaxCache {
    documents: LruCache<CacheKey, CachedDocument>,
    retained_bytes: usize,
}

impl Default for SyntaxCache {
    fn default() -> Self {
        Self {
            documents: LruCache::unbounded(),
            retained_bytes: 0,
        }
    }
}

impl SyntaxCache {
    fn get(&mut self, key: CacheKey) -> Option<Arc<HighlightedDocument>> {
        Some(self.documents.get(&key)?.document.clone())
    }

    fn remove(&mut self, key: CacheKey) {
        if let Some(removed) = self.documents.pop(&key) {
            self.retained_bytes = self.retained_bytes.saturating_sub(removed.retained_bytes);
        }
    }

    fn insert(&mut self, key: CacheKey, document: Arc<HighlightedDocument>) {
        self.remove(key);
        let spans = document.lines.iter().map(Vec::len).sum::<usize>();
        let retained_bytes = std::mem::size_of::<HighlightedDocument>()
            + document.lines.len() * std::mem::size_of::<Vec<HighlightSpan>>()
            + spans * std::mem::size_of::<HighlightSpan>();
        if retained_bytes > MAX_CACHE_BYTES {
            return;
        }
        self.retained_bytes = self.retained_bytes.saturating_add(retained_bytes);
        self.documents.put(
            key,
            CachedDocument {
                retained_bytes,
                document,
            },
        );
        while self.documents.len() > MAX_CACHE_DOCUMENTS || self.retained_bytes > MAX_CACHE_BYTES {
            let Some((_, removed)) = self.documents.pop_lru() else {
                break;
            };
            self.retained_bytes = self.retained_bytes.saturating_sub(removed.retained_bytes);
        }
    }
}

fn global_cache() -> &'static Mutex<SyntaxCache> {
    static CACHE: OnceLock<Mutex<SyntaxCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(SyntaxCache::default()))
}

pub fn hash64(value: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[cfg(feature = "highlight")]
fn syntax_set() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(two_face::syntax::extra_newlines)
}

pub fn detect_language(
    explicit: Option<&str>,
    path: Option<&str>,
    first_line: Option<&str>,
) -> Option<LanguageId> {
    explicit
        .and_then(language_for_alias)
        .or_else(|| path.and_then(language_for_path))
        .or_else(|| first_line.and_then(language_for_shebang))
}

pub fn language_for_alias(alias: &str) -> Option<LanguageId> {
    let alias = alias
        .trim()
        .split_ascii_whitespace()
        .next()?
        .trim_start_matches('.')
        .to_ascii_lowercase();
    Some(match alias.as_str() {
        "rust" | "rs" => LanguageId::Rust,
        "javascript" | "js" | "mjs" | "cjs" => LanguageId::JavaScript,
        "jsx" => LanguageId::Jsx,
        "typescript" | "ts" | "mts" | "cts" => LanguageId::TypeScript,
        "tsx" => LanguageId::Tsx,
        "python" | "py" | "python3" => LanguageId::Python,
        "go" | "golang" => LanguageId::Go,
        "json" => LanguageId::Json,
        "jsonc" => LanguageId::Jsonc,
        "bash" | "sh" | "shell" | "zsh" | "console" => LanguageId::Bash,
        "toml" => LanguageId::Toml,
        "markdown" | "md" => LanguageId::Markdown,
        "html" | "htm" => LanguageId::Html,
        "css" => LanguageId::Css,
        "yaml" | "yml" => LanguageId::Yaml,
        "c" | "h" => LanguageId::C,
        "cpp" | "c++" | "cc" | "cxx" | "hpp" => LanguageId::Cpp,
        "csharp" | "c#" | "cs" => LanguageId::CSharp,
        "java" => LanguageId::Java,
        "kotlin" | "kt" | "kts" => LanguageId::Kotlin,
        "swift" => LanguageId::Swift,
        "sql" => LanguageId::Sql,
        "xml" => LanguageId::Xml,
        "docker" | "dockerfile" => LanguageId::Dockerfile,
        "powershell" | "ps1" | "pwsh" => LanguageId::PowerShell,
        "lua" => LanguageId::Lua,
        "ruby" | "rb" => LanguageId::Ruby,
        "php" => LanguageId::Php,
        _ => return None,
    })
}

fn language_for_path(path: &str) -> Option<LanguageId> {
    let path = Path::new(path);
    let file_name = path.file_name()?.to_str()?.to_ascii_lowercase();
    if file_name == "dockerfile" {
        return Some(LanguageId::Dockerfile);
    }
    if matches!(
        file_name.as_str(),
        "cargo.toml" | "cargo.lock" | "pyproject.toml"
    ) {
        return Some(LanguageId::Toml);
    }
    language_for_alias(path.extension()?.to_str()?)
}

fn language_for_shebang(line: &str) -> Option<LanguageId> {
    let line = line.strip_prefix("#!")?.to_ascii_lowercase();
    if line.contains("python") {
        Some(LanguageId::Python)
    } else if line.contains("node") || line.contains("deno") || line.contains("bun") {
        Some(LanguageId::JavaScript)
    } else if line.contains("ruby") {
        Some(LanguageId::Ruby)
    } else if line.contains("php") {
        Some(LanguageId::Php)
    } else if line.contains("pwsh") || line.contains("powershell") {
        Some(LanguageId::PowerShell)
    } else if ["bash", "zsh", "/sh", " sh"]
        .iter()
        .any(|name| line.contains(name))
    {
        Some(LanguageId::Bash)
    } else {
        None
    }
}

#[cfg(feature = "highlight")]
fn syntax_for_language(language: LanguageId) -> Option<&'static SyntaxReference> {
    let set = syntax_set();
    let (names, extensions): (&[&str], &[&str]) = match language {
        LanguageId::Rust => (&["Rust"], &["rs"]),
        LanguageId::JavaScript => (&["JavaScript", "JavaScript (Babel)"], &["js"]),
        LanguageId::Jsx => (&["TypeScriptReact", "JavaScript (Babel)"], &["jsx", "tsx"]),
        LanguageId::TypeScript => (&["TypeScript"], &["ts"]),
        LanguageId::Tsx => (&["TypeScriptReact"], &["tsx"]),
        LanguageId::Python => (&["Python"], &["py"]),
        LanguageId::Go => (&["Go"], &["go"]),
        LanguageId::Json => (&["JSON"], &["json"]),
        LanguageId::Jsonc => (&["JSON with Comments", "JSONC", "JSON"], &["jsonc", "json"]),
        LanguageId::Bash => (&["Bourne Again Shell (bash)", "Bash"], &["sh", "bash"]),
        LanguageId::Toml => (&["TOML"], &["toml"]),
        LanguageId::Markdown => (&["Markdown"], &["md"]),
        LanguageId::Html => (&["HTML"], &["html"]),
        LanguageId::Css => (&["CSS"], &["css"]),
        LanguageId::Yaml => (&["YAML"], &["yaml", "yml"]),
        LanguageId::C => (&["C"], &["c"]),
        LanguageId::Cpp => (&["C++"], &["cpp", "cc", "cxx"]),
        LanguageId::CSharp => (&["C#"], &["cs"]),
        LanguageId::Java => (&["Java"], &["java"]),
        LanguageId::Kotlin => (&["Kotlin"], &["kt"]),
        LanguageId::Swift => (&["Swift"], &["swift"]),
        LanguageId::Sql => (&["SQL"], &["sql"]),
        LanguageId::Xml => (&["XML"], &["xml"]),
        LanguageId::Dockerfile => (&["Dockerfile"], &["dockerfile"]),
        LanguageId::PowerShell => (&["PowerShell"], &["ps1"]),
        LanguageId::Lua => (&["Lua"], &["lua"]),
        LanguageId::Ruby => (&["Ruby", "Ruby on Rails"], &["rb"]),
        LanguageId::Php => (&["PHP"], &["php"]),
    };
    names
        .iter()
        .find_map(|name| set.find_syntax_by_name(name))
        .or_else(|| {
            extensions
                .iter()
                .find_map(|ext| set.find_syntax_by_extension(ext))
        })
}

#[cfg(feature = "highlight")]
fn kind_for_stack(stack: &ScopeStack) -> Option<HighlightKind> {
    let mut best = None;
    for scope in stack.as_slice() {
        let Some(kind) = kind_for_scope_name(&scope.build_string()) else {
            continue;
        };
        if best.is_none_or(|previous: HighlightKind| kind.precedence() >= previous.precedence()) {
            best = Some(kind);
        }
    }
    best
}

/// Parser state saved every this many lines, so a later highlight of a source sharing
/// those lines (a file being edited, a log or a streamed answer growing) resumes there.
#[cfg(feature = "highlight")]
const CHECKPOINT_LINES: usize = 64;
/// Sources kept for resuming, the most recent first.
#[cfg(feature = "highlight")]
const RESUMABLE_SOURCES: usize = 8;

#[cfg(feature = "highlight")]
struct Resumable {
    key: CacheKey,
    line_hashes: Vec<u64>,
    lines: Vec<Vec<HighlightSpan>>,
    /// The parser before line `index * CHECKPOINT_LINES`.
    checkpoints: Vec<(ParseState, ScopeStack)>,
}

// Per thread: a parser state holds regex scratch space that is not `Send`.
#[cfg(feature = "highlight")]
thread_local! {
    // Already `const`: clippy misreads the expansion on targets without native TLS (Android).
    #[allow(clippy::missing_const_for_thread_local)]
    static RESUMABLE: std::cell::RefCell<Vec<Resumable>> = const { std::cell::RefCell::new(Vec::new()) };
}

thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static LINES_PARSED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Drops this thread's resumable parser states: the next highlight of a grown source starts from
/// scratch.
pub fn release_resumable() {
    #[cfg(feature = "highlight")]
    RESUMABLE.with(|sources| *sources.borrow_mut() = Vec::new());
}

/// Lines the highlighter has parsed on this thread so far; a resumed highlight adds only the
/// lines after the checkpoint it resumed at.
pub fn lines_parsed() -> u64 {
    LINES_PARSED.with(std::cell::Cell::get)
}

#[cfg(feature = "highlight")]
fn highlight(key: CacheKey, source: &str) -> Option<HighlightedDocument> {
    let language = key.language;
    if source.len() > DEFAULT_MAX_SOURCE_BYTES {
        return None;
    }
    let syntax = syntax_for_language(language)?;
    let set = syntax_set();
    if source.is_empty() {
        return Some(HighlightedDocument {
            language,
            lines: vec![Vec::new()],
        });
    }
    let source_lines: Vec<&str> = source.split_inclusive('\n').collect();
    let line_hashes: Vec<u64> = source_lines.iter().map(|line| hash64(line)).collect();
    // The earlier source with the most leading lines in common: those keep their spans and
    // the parse resumes at the last checkpoint inside them.
    let mut sources = RESUMABLE.with(|sources| std::mem::take(&mut *sources.borrow_mut()));
    let mut lines = Vec::with_capacity(source_lines.len());
    let mut checkpoints = Vec::with_capacity(source_lines.len() / CHECKPOINT_LINES + 1);
    let mut state = (ParseState::new(syntax), ScopeStack::new());
    if let Some((index, shared)) = sources
        .iter()
        .enumerate()
        .filter(|(_, earlier)| earlier.key.language == language)
        .map(|(index, earlier)| {
            let shared = earlier
                .line_hashes
                .iter()
                .zip(&line_hashes)
                .take_while(|(a, b)| a == b)
                .count();
            (index, shared)
        })
        .max_by_key(|(_, shared)| *shared)
        && shared >= CHECKPOINT_LINES
    {
        let earlier = sources.remove(index);
        // All of it starts this source, to the byte (a streamed token mostly extends the last,
        // unfinished line): an earlier version of a growing source, whose document leaves the
        // cache rather than keep every version. A source that only shares a start (the other
        // side of a diff) may still be shown, and stays.
        let prefix = earlier.key.source_len;
        if prefix < source.len()
            && source.is_char_boundary(prefix)
            && hash64(&source[..prefix]) == earlier.key.source_hash
            && let Ok(mut cache) = global_cache().lock()
        {
            cache.remove(earlier.key);
        }
        let resume = (shared / CHECKPOINT_LINES).min(earlier.checkpoints.len() - 1);
        let start = resume * CHECKPOINT_LINES;
        let mut earlier_lines = earlier.lines;
        earlier_lines.truncate(start);
        lines = earlier_lines;
        let mut earlier_checkpoints = earlier.checkpoints;
        earlier_checkpoints.truncate(resume + 1);
        state = earlier_checkpoints.pop()?;
        checkpoints = earlier_checkpoints;
    }
    let earlier_sources = sources;
    let resumed_lines = lines.len();
    LINES_PARSED
        .with(|parsed| parsed.set(parsed.get() + (source_lines.len() - resumed_lines) as u64));
    let mut total_spans: usize = lines.iter().map(Vec::len).sum();
    let (parse_state, stack) = &mut state;
    for (index, line) in source_lines.iter().enumerate().skip(lines.len()) {
        if index % CHECKPOINT_LINES == 0 {
            checkpoints.push((parse_state.clone(), stack.clone()));
        }
        let operations = parse_state.parse_line(line, set).ok()?;
        let mut spans = Vec::new();
        for (range, operation) in ScopeRangeIterator::new(&operations, line) {
            stack.apply(operation).ok()?;
            if range.is_empty() {
                continue;
            }
            let Some(kind) = kind_for_stack(stack) else {
                continue;
            };
            spans.push(HighlightSpan { range, kind });
            total_spans += 1;
            if total_spans > DEFAULT_MAX_SPANS {
                return None;
            }
        }
        lines.push(spans);
    }
    let document = HighlightedDocument {
        language,
        lines: lines.clone(),
    };
    let mut sources = earlier_sources;
    sources.insert(
        0,
        Resumable {
            key,
            line_hashes,
            lines,
            checkpoints,
        },
    );
    sources.truncate(RESUMABLE_SOURCES);
    RESUMABLE.with(|kept| *kept.borrow_mut() = sources);
    Some(document)
}

/// Built without the "highlight" feature (tarve_native's "syntax"): code renders unhighlighted.
#[cfg(not(feature = "highlight"))]
fn highlight(_key: CacheKey, _source: &str) -> Option<HighlightedDocument> {
    None
}

pub fn highlight_cached(
    source: &str,
    explicit_language: Option<&str>,
    path: Option<&str>,
) -> Option<Arc<HighlightedDocument>> {
    let language = detect_language(explicit_language, path, source.lines().next())?;
    highlight_cached_language(source, language, hash64(source))
}

/// `highlight_cached` for a detected language and the source's `hash64`.
pub fn highlight_cached_language(
    source: &str,
    language: LanguageId,
    source_hash: u64,
) -> Option<Arc<HighlightedDocument>> {
    let key = CacheKey {
        language,
        source_hash,
        source_len: source.len(),
    };
    if let Ok(mut cache) = global_cache().lock()
        && let Some(document) = cache.get(key)
    {
        return Some(document);
    }
    let document = Arc::new(highlight(key, source)?);
    if let Ok(mut cache) = global_cache().lock() {
        cache.insert(key, document.clone());
    }
    Some(document)
}

#[cfg(all(test, feature = "highlight"))]
mod tests {
    use super::*;

    #[test]
    fn detects_explicit_path_and_shebang_languages() {
        assert_eq!(
            detect_language(Some("tsx"), Some("a.rs"), None),
            Some(LanguageId::Tsx)
        );
        assert_eq!(
            detect_language(None, Some("Cargo.toml"), None),
            Some(LanguageId::Toml)
        );
        assert_eq!(
            detect_language(None, None, Some("#!/usr/bin/env python3")),
            Some(LanguageId::Python)
        );
    }

    #[test]
    fn typescript_and_tsx_are_available_in_the_extended_syntax_set() {
        let ts = highlight_cached("const value: string = 'ok';", Some("ts"), None).unwrap();
        assert_eq!(ts.language, LanguageId::TypeScript);
        assert!(
            ts.lines
                .iter()
                .flatten()
                .any(|span| span.kind == HighlightKind::Keyword)
        );

        let tsx = highlight_cached("const el = <Button value={1} />;", Some("tsx"), None).unwrap();
        assert_eq!(tsx.language, LanguageId::Tsx);
        assert!(!tsx.lines.is_empty());
    }

    #[test]
    fn pathological_sources_fall_back_to_plain_text() {
        let source = "x".repeat(DEFAULT_MAX_SOURCE_BYTES + 1);
        assert!(highlight_cached(&source, Some("js"), None).is_none());
    }

    #[test]
    fn repeated_documents_reuse_the_same_cached_arc() {
        let source = "fn cache_probe() -> u32 { 7 }";
        let first = highlight_cached(source, Some("rust"), None).unwrap();
        let second = highlight_cached(source, Some("rust"), None).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn a_growing_source_keeps_only_its_latest_document_cached() {
        let line = |i: usize| format!("fn cache_growth_probe_{i}() -> u32 {{ {i} }}\n");
        let mut source: String = (0..200).map(line).collect();
        let first = highlight_cached(&source, Some("rust"), None).unwrap();
        for i in 200..210 {
            source.push_str(&line(i));
            highlight_cached(&source, Some("rust"), None).unwrap();
        }
        let first_source: String = (0..200).map(line).collect();
        let again = highlight_cached(&first_source, Some("rust"), None).unwrap();
        assert!(
            !Arc::ptr_eq(&first, &again),
            "the version it grew from stayed cached"
        );
        assert_eq!(first, again);
    }

    #[test]
    fn a_source_streamed_into_its_last_line_keeps_only_its_latest_document_cached() {
        let line = |i: usize| format!("fn cache_stream_probe_{i}() -> u32 {{ {i} }}\n");
        let mut source: String = (0..200).map(line).collect();
        source.push_str("fn tail");
        let first_source = source.clone();
        let first = highlight_cached(&source, Some("rust"), None).unwrap();
        for token in ["_a", "_b", "() {", " 1 }"] {
            source.push_str(token);
            highlight_cached(&source, Some("rust"), None).unwrap();
        }
        let again = highlight_cached(&first_source, Some("rust"), None).unwrap();
        assert!(
            !Arc::ptr_eq(&first, &again),
            "the version it grew from stayed cached"
        );
        assert_eq!(first, again);
    }

    #[test]
    fn two_sources_sharing_a_start_both_stay_cached() {
        let line = |i: usize| format!("fn shared_start_probe_{i}() -> u32 {{ {i} }}\n");
        let start: String = (0..200).map(line).collect();
        let before = format!("{start}fn before_side() {{}}\n");
        let after = format!("{start}fn after_side() {{}}\nfn added() {{}}\n");
        let first_before = highlight_cached(&before, Some("rust"), None).unwrap();
        let first_after = highlight_cached(&after, Some("rust"), None).unwrap();
        let again_before = highlight_cached(&before, Some("rust"), None).unwrap();
        let again_after = highlight_cached(&after, Some("rust"), None).unwrap();
        assert!(
            Arc::ptr_eq(&first_before, &again_before),
            "the other side left the cache"
        );
        assert!(Arc::ptr_eq(&first_after, &again_after));
    }

    #[test]
    fn a_resumed_highlight_matches_a_fresh_one() {
        let line = |i: usize| match i % 5 {
            0 => format!("/* comment {i}\n"),
            1 => format!("   still in the comment */ let s{i} = \"str\";\n"),
            2 => format!("fn f{i}(x: u32) -> u32 {{ x + {i} }}\n"),
            3 => format!("let t{i} = r#\"raw\n"),
            _ => format!("string\"#; // {i}\n"),
        };
        let source: String = (0..400).map(line).collect();
        let rust = |source: &str| {
            let key = CacheKey {
                language: LanguageId::Rust,
                source_hash: hash64(source),
                source_len: source.len(),
            };
            highlight(key, source).unwrap()
        };
        let fresh = |source: &str| {
            RESUMABLE.with(|sources| sources.borrow_mut().clear());
            rust(source)
        };
        let mut grown = source.clone();
        let first = fresh(&grown);
        for i in 400..470 {
            grown.push_str(&line(i));
            let resumed = rust(&grown);
            assert_eq!(resumed, fresh(&grown), "after appending line {i}");
            rust(&grown);
        }
        // An edit that opens a comment changes every line after it.
        let edited = source.replacen("fn f202", "/* fn f202", 1);
        rust(&source);
        let resumed = rust(&edited);
        assert_eq!(resumed, fresh(&edited));
        assert_ne!(
            resumed.lines[203], first.lines[203],
            "the line after is in the comment"
        );
    }
}
