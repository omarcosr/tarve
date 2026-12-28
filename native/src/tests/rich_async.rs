//! Markdown and code over `RICH_SYNC_BYTES` parse on the rich worker: the update never waits, a
//! rendering stays up while its source is only appended to, a node with none (or whose source
//! was replaced) shows its next frame rendered, and only a result for the node's current source
//! lands.
use super::*;
use crate::rich::worker::{PANIC_PROBE, stall};
use crate::rich::{self, RichContent};
use crate::tree::RICH_SYNC_BYTES;

/// Markdown of at least `bytes`, its prose, lists and fences tagged with `tag`.
fn markdown_of(tag: &str, bytes: usize) -> String {
    let mut source = String::new();
    let mut i = 0;
    while source.len() <= bytes {
        source.push_str(&format!(
            "## {tag} {i}\n\nSome **bold** text, a [link](https://example.com/{i}) and `code`.\n\n\
             - [x] done {i}\n- [ ] open\n\n```rust\nfn {tag}_{i}() -> u32 {{ {i} }}\n```\n\n"
        ));
        i += 1;
    }
    source
}

fn large_markdown(tag: &str) -> String {
    markdown_of(tag, RICH_SYNC_BYTES)
}

fn markdown_node(id: &str, source: &str) -> Node {
    let mut node = node(id, "markdown", json!({"width":600}), vec![]);
    node.extra_mut().source = source.into();
    node
}

fn markdown(source: &str) -> Node {
    markdown_node("doc", source)
}

fn code(text: &str) -> Node {
    let mut node = node("doc", "code", json!({"width":600}), vec![]);
    node.text = text.into();
    node.extra_mut().language = "rust".into();
    node
}

fn shown_by(tree: &Tree, id: &str) -> (String, RichContent) {
    let node = &tree.entries[id].node;
    (node.text.clone(), (**node.rich.as_ref().unwrap()).clone())
}

fn shown(tree: &Tree) -> (String, RichContent) {
    shown_by(tree, "doc")
}

fn frame(tree: &mut Tree) {
    tree.compute(640.0, 480.0).unwrap();
}

fn settle(tree: &mut Tree) {
    tree.wait_rich_worker();
    frame(tree);
}

#[test]
fn large_markdown_first_shows_rendered_and_streams_over_its_last_rendering() {
    let source = large_markdown("first_doc");
    let mut tree = Tree::new(root(vec![markdown(&source)]));
    // Nothing rendered yet: the first frame waits for the parse instead of showing the source.
    frame(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&source));
    assert!(tree.text.layouts.contains_key(&tree.key_of("doc")));
    assert!(tree.take_rich_landed(), "assistive technology is not told");

    tree.scene(1.0);

    // Streaming: the last rendering stays up, asking for no frame; the next frame waits for the
    // small result and shows it.
    let grown = format!("{source}One more **streamed** line.\n");
    tree.update(root(vec![markdown(&grown)]));
    assert_eq!(shown(&tree), rich::markdown(&source));
    assert!(
        !(tree.dirty.paint || tree.dirty.layout || tree.dirty.text),
        "an update that changes nothing shown asked for a frame"
    );
    frame(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&grown));
}

#[test]
fn a_replaced_markdown_source_never_shows_the_old_document() {
    let old = large_markdown("old_doc");
    let mut tree = Tree::new(root(vec![markdown(&old)]));
    frame(&mut tree);
    // Too large for a frame to wait for it, were it only appended to.
    let replaced = markdown_of("replaced_doc", 16 * 1024);
    tree.update(root(vec![markdown(&replaced)]));
    frame(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&replaced));
}

#[test]
fn a_result_for_a_replaced_source_never_lands() {
    let (a, b, c) = (
        large_markdown("alpha"),
        large_markdown("beta"),
        large_markdown("gamma"),
    );
    // Replaced before any frame: the first frame shows A, never B nor A's source.
    let mut tree = Tree::new(root(vec![markdown(&b)]));
    tree.update(root(vec![markdown(&a)]));
    frame(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&a));
    settle(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&a));
    // B's result waits to be taken when C replaces it.
    tree.update(root(vec![markdown(&b)]));
    tree.wait_rich_worker();
    tree.update(root(vec![markdown(&c)]));
    frame(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&c));

    // A small source parses with the update; the large one's job before it is dropped.
    tree.update(root(vec![markdown(&b)]));
    tree.update(root(vec![markdown("# Small")]));
    assert_eq!(shown(&tree), rich::markdown("# Small"));
    settle(&mut tree);
    assert_eq!(shown(&tree), rich::markdown("# Small"));
}

#[test]
fn a_removed_or_shrunk_node_drops_its_queued_job() {
    let held = format!("{}{}", stall::probe(2), large_markdown("held"));
    let doc = large_markdown("removed");
    let shrunk = large_markdown("shrunk");
    // The worker is held on the first job while the other two wait in its queue.
    let mut tree = Tree::new(root(vec![
        markdown_node("held", &held),
        markdown_node("doc", &doc),
        markdown_node("shrunk", &shrunk),
    ]));
    tree.update(root(vec![
        markdown_node("held", &held),
        markdown_node("shrunk", "# Small"),
    ]));
    stall::release(2);
    tree.wait_rich_worker();
    assert_eq!(tree.rich_results_waiting(), ["held"]);
}

#[test]
fn a_parser_panic_reaches_the_frame_as_it_reached_the_update() {
    let source = format!("{}{PANIC_PROBE}\n", large_markdown("panicking"));
    let fine = large_markdown("beside_panic");
    let mut tree = Tree::new(root(vec![
        markdown_node("doc", &source),
        markdown_node("fine", &fine),
    ]));
    let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| frame(&mut tree)));
    assert!(first.is_err(), "the parser's panic was swallowed");
    // The result done beside it landed before the panic went on.
    assert_eq!(shown_by(&tree, "fine"), rich::markdown(&fine));
    // Raised once: the frames after it no longer wait for that parse.
    frame(&mut tree);
    let fixed = large_markdown("fixed");
    tree.update(root(vec![markdown(&fixed), markdown_node("fine", &fine)]));
    frame(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&fixed));
}

#[test]
fn code_keeps_its_last_highlight_only_when_appended_to() {
    let line = |i: usize| format!("fn appended_code_{i}(x: u32) -> u32 {{ x * {i} }}\n");
    let mut text = String::new();
    let mut i = 0;
    while text.len() <= RICH_SYNC_BYTES {
        text.push_str(&line(i));
        i += 1;
    }
    let highlighted = |text: &str| (text.to_string(), rich::code(text, Some("rust"), None));
    let mut tree = Tree::new(root(vec![code(&text)]));
    frame(&mut tree);
    assert_eq!(shown(&tree), highlighted(&text));

    let grown = format!("{text}{}", line(i));
    tree.update(root(vec![code(&grown)]));
    assert_eq!(shown(&tree), (grown.clone(), highlighted(&text).1));
    frame(&mut tree);
    assert_eq!(shown(&tree), highlighted(&grown));

    // Not an append: no frame shows it unstyled.
    let edited = grown.replacen("fn appended_code_0", "/* opened */ fn appended_code_0", 1);
    tree.update(root(vec![code(&edited)]));
    frame(&mut tree);
    assert_eq!(shown(&tree), highlighted(&edited));
}

#[test]
fn a_node_streamed_faster_than_it_parses_keeps_showing_its_stream() {
    // Too long for a frame to wait for: its results land when they come.
    let first = markdown_of("streamed", 24 * 1024);
    let mut tree = Tree::new(root(vec![markdown(&first)]));
    frame(&mut tree);
    // Its next parse is held at a gate, and the stream grows again meanwhile.
    let parsing = format!("{first}{}One more line.\n", stall::probe(44));
    tree.update(root(vec![markdown(&parsing)]));
    stall::wait_stalled(44);
    let newest = format!("{parsing}And another.\n");
    // A node queued ahead holds the newest parse back once the held one finishes.
    let ahead = format!("{}{}", stall::probe(45), large_markdown("ahead"));
    tree.update(root(vec![
        markdown_node("ahead", &ahead),
        markdown(&newest),
    ]));
    stall::release(44);
    stall::wait_stalled(45);
    tree.collect_rich();
    // The finished parse shows, though the stream outgrew it before it landed.
    assert_eq!(shown(&tree), rich::markdown(&parsing));
    stall::release(45);
    settle(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&newest));
}

#[test]
fn a_highlight_for_another_language_never_lands_over_the_code() {
    let line = |i: usize| format!("export const relabeled_{i} = measure({i}, \"line {i}\");\n");
    // Over what a frame waits for once it is appended to.
    let text: String = (0..60).map(line).collect();
    let typescript = |text: &str| {
        let mut node = code(text);
        node.extra_mut().language = "typescript".into();
        node
    };
    // Its Rust highlight is done but not taken when it turns TypeScript and grows.
    let mut tree = Tree::new(root(vec![code(&text)]));
    tree.wait_rich_worker();
    let ahead = format!("{}{}", stall::probe(46), large_markdown("relabel_ahead"));
    tree.update(root(vec![
        markdown_node("ahead", &ahead),
        typescript(&text),
    ]));
    stall::wait_stalled(46);
    let grown = format!("{text}{}", line(60));
    tree.update(root(vec![
        markdown_node("ahead", &ahead),
        typescript(&grown),
    ]));
    tree.collect_rich();
    assert_eq!(shown(&tree), (grown.clone(), RichContent::plain()));
    stall::release(46);
    settle(&mut tree);
    assert_eq!(
        shown(&tree),
        (grown.clone(), rich::code(&grown, Some("typescript"), None))
    );
}

#[test]
fn a_node_updated_faster_than_it_parses_does_not_hold_back_the_next_one() {
    let a = |tag: &str, gate: u32| format!("{}{}", stall::probe(gate), large_markdown(tag));
    let mut tree = Tree::new(root(vec![
        markdown_node("a", &a("starve_a0", 41)),
        markdown_node("b", &large_markdown("starve_b0")),
    ]));
    // A parses (held at its gate) while B waits in the queue; both update.
    stall::wait_stalled(41);
    tree.update(root(vec![
        markdown_node("a", &a("starve_a1", 42)),
        markdown_node("b", &large_markdown("starve_b1")),
    ]));
    stall::release(41);
    // A's next parse has started: B, queued before it, is done by then.
    stall::wait_stalled(42);
    let waiting = tree.rich_results_waiting();
    stall::release(42);
    tree.wait_rich_worker();
    assert!(
        waiting.iter().any(|id| id == "b"),
        "B waited behind A's next parse: {waiting:?}"
    );
}

#[test]
fn a_line_appended_to_short_code_lands_highlighted_in_the_next_frame() {
    // Under a resume checkpoint, all 2 KB highlight again: still within the frame's wait.
    let line = |i: usize| format!("pub fn streamed_code_{i}(x: u32) -> u32 {{ x * {i} + 7 }}\n");
    let text: String = (0..34).map(line).collect();
    let mut tree = Tree::new(root(vec![code(&text)]));
    frame(&mut tree);
    let grown = format!("{text}{}", line(34));
    tree.update(root(vec![code(&grown)]));
    frame(&mut tree);
    assert_eq!(
        shown(&tree),
        (grown.clone(), rich::code(&grown, Some("rust"), None))
    );
}

#[test]
fn a_document_too_long_to_parse_within_the_wait_is_not_waited_for() {
    // Parsing all of it from scratch is far over what a frame waits for.
    let source = markdown_of("many_fences", 120 * 150);
    let mut tree = Tree::new(root(vec![markdown(&source)]));
    frame(&mut tree);
    // Held at its gate, it cannot be done before the frame unless the frame waits for it.
    let grown = format!("{source}{}One more line.\n", stall::probe(47));
    tree.update(root(vec![markdown(&grown)]));
    // A frame that waits for it would hang at the gate: past a deadline, the gate opens.
    let (framed, deadline) = std::sync::mpsc::channel::<()>();
    let opened = std::thread::spawn(move || {
        let opened = deadline
            .recv_timeout(std::time::Duration::from_secs(5))
            .is_err();
        if opened {
            stall::release(47);
        }
        opened
    });
    frame(&mut tree);
    framed.send(()).ok();
    assert!(
        !opened.join().unwrap(),
        "the frame waited for a parse too long to wait for"
    );
    assert_eq!(shown(&tree), rich::markdown(&source));
    stall::release(47);
    settle(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&grown));
}

fn chat_chunk(i: usize) -> String {
    let mut chunk = format!("### Part {i}\n\nStreaming answer text, part {i}.\n\n```ts\n");
    // A new fence: past the first chunk, too long for the frame to wait for its highlight.
    for line in 0..50 {
        chunk.push_str(&format!(
            "export const chat_{i}_{line} = compute({line}, \"part {i}\");\n"
        ));
    }
    chunk.push_str("```\n\n");
    chunk
}

fn chat_scene(source: &str) -> Node {
    let mut doc = markdown(source);
    doc.style = crate::protocol::style_from_json(&json!({"width": 380}));
    root(vec![node(
        "chat",
        "scroll",
        json!({"width": 400, "height": 200}),
        vec![doc],
    )])
}

#[test]
fn a_scroll_held_for_a_result_applies_once_and_not_after_the_user_scrolled() {
    let mut source = format!("{}{}", chat_chunk(0), chat_chunk(1));
    let mut tree = Tree::new(chat_scene(&source));
    frame(&mut tree);
    let to_end = |tree: &mut Tree, source: &mut String, part: usize| {
        source.push_str(&chat_chunk(part));
        tree.update(chat_scene(source));
        tree.request_scroll_to("chat", None, Some(1e9), false)
            .unwrap();
        frame(tree);
    };

    // Once: it reaches the end of the content that landed, and no later result moves it.
    to_end(&mut tree, &mut source, 2);
    settle(&mut tree);
    let reached = tree.entries["chat"].scroll;
    assert_eq!(reached, tree.entries["chat"].scroll_max);
    source.push_str(&chat_chunk(3));
    tree.update(chat_scene(&source));
    frame(&mut tree);
    settle(&mut tree);
    assert_eq!(tree.entries["chat"].scroll, reached);
    assert!(tree.entries["chat"].scroll_max > reached);

    // The user scrolled before the result landed: they keep their place.
    to_end(&mut tree, &mut source, 4);
    tree.scroll_to_2d("chat", 0.0, 0.0);
    settle(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&source));
    assert_eq!(tree.entries["chat"].scroll, 0.0);
}

#[test]
fn a_held_scroll_waits_for_the_results_inside_its_target() {
    let log_line = |i: usize| format!("export const log_{i} = record({i}, \"entry {i}\");\n");
    let scene = |source: &str, lines: usize| {
        let mut log = node("log", "code", json!({"width": 600}), vec![]);
        log.text = (0..lines).map(log_line).collect();
        log.extra_mut().language = "typescript".into();
        let mut scene = chat_scene(source);
        scene.children.insert(0, log);
        scene
    };
    let mut source = format!("{}{}", chat_chunk(0), chat_chunk(1));
    let mut tree = Tree::new(scene(&source, 60));
    frame(&mut tree);
    // The log outside the chat lands first; the answer inside it is held at its gate.
    source.push_str(&format!("{}{}", stall::probe(43), chat_chunk(2)));
    tree.update(scene(&source, 61));
    tree.request_scroll_to("chat", None, Some(1e9), false)
        .unwrap();
    frame(&mut tree);
    stall::wait_stalled(43);
    tree.collect_rich();
    frame(&mut tree);
    stall::release(43);
    settle(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&source));
    let chat = &tree.entries["chat"];
    assert_eq!(chat.scroll, chat.scroll_max);
}

#[test]
fn scrolling_to_the_end_with_each_streamed_chunk_ends_at_the_real_end() {
    let (chunk, scene) = (chat_chunk, chat_scene);
    let mut source = String::new();
    let mut tree = Tree::new(scene(""));
    frame(&mut tree);
    while source.len() < 15 * 1024 {
        source.push_str(&chunk(source.len()));
        tree.update(scene(&source));
        tree.request_scroll_to("chat", None, Some(1e9), false)
            .unwrap();
        frame(&mut tree);
    }
    // The last results land after their frame, as from the worker's wake.
    tree.wait_rich_worker();
    tree.collect_rich();
    frame(&mut tree);
    assert_eq!(shown(&tree), rich::markdown(&source));
    let chat = &tree.entries["chat"];
    assert!(chat.scroll_max > 0.0);
    assert_eq!(chat.scroll, chat.scroll_max);
}
