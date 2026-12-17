//! Markdown and code over `RICH_SYNC_BYTES` parse and highlight on `rich::worker`, so the update
//! never waits for them. A rendering already shown stays until the new one lands when the source
//! was only appended to; the next frame waits for the new one when parsing all of it from scratch
//! fits `WAIT_BUDGET_MS`, and otherwise it lands on a later frame. A node with no
//! rendering showing, or whose source was replaced, makes the next frame wait for its job rather
//! than show the source unstyled or the old document. A result lands only while the node still
//! has the source it was made for.
use super::*;
use crate::rich::worker::{self, Input, Job, MarkdownScan, Output};

/// Markdown sources and code texts up to this many bytes parse and highlight with the update:
/// at most about 1 ms. Highlighting is the cost (release, new text each time, median): TypeScript
/// 0.83 ms at 512 bytes and 1.28 ms at 768, Rust 0.31 and 0.50, Markdown with fenced TypeScript
/// 0.19 and 0.34; Markdown prose without fences 0.8 ms at 64 KB.
pub(crate) const RICH_SYNC_BYTES: usize = 512;

/// A frame waits for an appended source's result when parsing it from scratch costs at most
/// this: no cache or resume state is counted on, so the wait never runs over it (behind a job
/// already running at most). Results that size were parsed with the update before they moved to
/// the worker, so waiting for them is never slower than that was, and 4 ms leaves most of a
/// 60 Hz frame (16.7 ms) to layout and paint.
const WAIT_BUDGET_MS: f64 = 4.0;
/// Highlighting TypeScript, the slowest grammar measured (above): 1.6 ms per KB.
const CODE_MS_PER_BYTE: f64 = 1.6 / 1024.0;
/// Parsing Markdown prose (above): 0.8 ms per 64 KB.
const PROSE_MS_PER_BYTE: f64 = 0.8 / 65536.0;

/// A `scrollTo` request: (id, x, y, smooth).
pub(super) type ScrollRequest = (String, Option<crate::protocol::ScrollX>, Option<f64>, bool);
/// A request held for the rich results inside its target: the scroll it reached, and each node
/// with the generation whose result it waits for.
pub(super) type HeldScroll = (ScrollRequest, f64, Vec<(String, u64)>);

/// The job a node waits for.
pub(super) struct RichPending {
    /// None once the job panicked: nothing comes for it.
    generation: Option<u64>,
    /// No rendering of the node shows.
    unrendered: bool,
    /// The next frame waits for the job: the node shows no rendering, or the job is expected
    /// within `WAIT_BUDGET_MS`.
    frame_waits: bool,
    /// The generation of the result the node shows, when an earlier one landed meanwhile.
    landed: u64,
}

/// Whether `node` equals `previous` but for its Markdown source: still showing the previous
/// rendering, it looks the same and needs no frame until its own rendering lands.
pub(super) fn same_but_source(node: &mut Node, previous: &Node) -> bool {
    let source = std::mem::replace(
        &mut node.extra_mut().source,
        previous.extra().source.clone(),
    );
    let same = *node == *previous;
    node.extra_mut().source = source;
    same
}

/// The cost in ms of rendering `source` from scratch: all of it parsed as prose, and every
/// fence's lines highlighted. The fences are found as CommonMark opens and closes them at the
/// start of a line; those inside lists and quotes count as prose, which only a document made of
/// such fences underestimates.
/// `from`: the scan of a source this one starts with (`MarkdownScan`: scanned, fences, open),
/// to go on from. With the cost, the scan of this one.
fn markdown_ms(source: &str, from: Option<MarkdownState>) -> (f64, MarkdownState) {
    let (scanned, mut fences, mut open) = from.unwrap_or((0, 0, None));
    let rest = &source[scanned..];
    let complete = rest.rfind('\n').map_or(0, |end| end + 1);
    for line in rest[..complete].split_inclusive('\n') {
        markdown_line(line, &mut fences, &mut open);
    }
    let state = (scanned + complete, fences, open);
    if complete < rest.len() {
        markdown_line(&rest[complete..], &mut fences, &mut open);
    }
    (
        PROSE_MS_PER_BYTE * source.len() as f64 + CODE_MS_PER_BYTE * fences as f64,
        state,
    )
}

/// `markdown_ms`'s scan state: bytes scanned, fenced bytes among them and the fence open.
type MarkdownState = (usize, usize, Option<(u8, usize)>);

/// One line of `markdown_ms`'s scan: counted in `fences` inside a fence, or opening or closing one.
fn markdown_line(line: &str, fences: &mut usize, open: &mut Option<(u8, usize)>) {
    let text = line.trim_end_matches(['\n', '\r']);
    let body = text.trim_start_matches(' ');
    let indented = text.len() - body.len() >= 4;
    let marker = body
        .bytes()
        .next()
        .filter(|byte| matches!(byte, b'`' | b'~'));
    let run = marker.map_or(0, |marker| {
        body.bytes().take_while(|byte| *byte == marker).count()
    });
    match *open {
        Some((fence, count)) => {
            if !indented && marker == Some(fence) && run >= count && body[run..].trim().is_empty() {
                *open = None;
            } else {
                *fences += line.len();
            }
        }
        None => {
            if let Some(marker) = marker
                && !indented
                && run >= 3
                && !(marker == b'`' && body[run..].contains('`'))
            {
                *open = Some((marker, run));
            }
        }
    }
}

impl Tree {
    /// A node whose Markdown source or code changed: forgets the job it waited for and, when the
    /// new input is too large to parse with the update, queues one and sets what the node holds
    /// until it lands. `Some(true)`: it shows what it showed before. `None`: parse it now.
    pub(super) fn queue_rich(&mut self, node: &mut Node, previous: Option<&Entry>) -> Option<bool> {
        // A job still queued keeps its place in the queue (`Worker::push` replaces it), so a node
        // updated faster than it parses cannot hold back the nodes queued after it.
        let waited = if self.rich_pending.is_empty() {
            None
        } else {
            self.rich_pending.remove(&node.id)
        };
        let landed = waited.as_ref().map_or(0, |pending| pending.landed);
        // Made from this node's previous source (each new one comes here), if any.
        let scan = self
            .rich_worker
            .markdown_scan
            .take_if(|scan| scan.id == node.id);
        let len = match node.kind.as_str() {
            "markdown" => node.extra().source.len(),
            "code" => node.text.len(),
            _ => 0,
        };
        if !worker::BACKGROUND || len <= RICH_SYNC_BYTES {
            if waited.is_some() {
                self.rich_worker.cancel(&node.id);
            }
            return None;
        }
        let previous = previous
            .filter(|entry| entry.node.kind == node.kind)
            .filter(|_| !waited.is_some_and(|pending| pending.unrendered));
        let (input, appended_ms) = if node.kind == "markdown" {
            let appended = previous
                .filter(|entry| node.extra().source.starts_with(&entry.node.extra().source));
            let input = Input::Markdown(
                node.extra().source.clone(),
                appended.and_then(|entry| entry.node.rich.clone()),
            );
            // Appended to: the last rendering is the start of the new one.
            match appended.map(|entry| &*entry.node) {
                Some(prev) => {
                    node.text.clone_from(&prev.text);
                    node.rich.clone_from(&prev.rich);
                    let ms = (PROSE_MS_PER_BYTE * len as f64 <= WAIT_BUDGET_MS).then(|| {
                        let from = scan
                            .as_ref()
                            .filter(|scan| scan.len == prev.extra().source.len())
                            .map(|scan| (scan.scanned, scan.fences, scan.open));
                        let (ms, (scanned, fences, open)) = markdown_ms(&node.extra().source, from);
                        self.rich_worker.markdown_scan = Some(MarkdownScan {
                            id: scan.map_or_else(|| node.id.clone(), |scan| scan.id),
                            len,
                            scanned,
                            fences,
                            open,
                        });
                        ms
                    });
                    (input, Some(ms))
                }
                None => {
                    node.text = String::new();
                    node.rich = Some(Arc::new(RichContent::plain()));
                    (input, None)
                }
            }
        } else {
            let input = Input::Code {
                text: node.text.clone(),
                language: (!node.extra().language.is_empty())
                    .then(|| node.extra().language.clone()),
                path: (!node.extra().path.is_empty()).then(|| node.extra().path.clone()),
            };
            // Appended to: the last highlight still styles the text it had.
            match previous.map(|entry| &*entry.node).filter(|prev| {
                prev.extra().language == node.extra().language
                    && prev.extra().path == node.extra().path
                    && node.text.starts_with(&prev.text)
            }) {
                Some(prev) => {
                    node.rich.clone_from(&prev.rich);
                    (input, Some(Some(CODE_MS_PER_BYTE * len as f64)))
                }
                None => {
                    node.rich = Some(Arc::new(RichContent::plain()));
                    (input, None)
                }
            }
        };
        let unrendered = appended_ms.is_none();
        let frame_waits = match appended_ms {
            None => true,
            Some(ms) => ms.is_some_and(|ms| ms <= WAIT_BUDGET_MS),
        };
        self.rich_generation += 1;
        let generation = self.rich_generation;
        self.rich_pending.insert(
            node.id.clone(),
            RichPending {
                generation: Some(generation),
                unrendered,
                frame_waits,
                landed,
            },
        );
        self.rich_worker.push(Job {
            id: node.id.clone(),
            generation,
            input,
        });
        Some(node.kind == "markdown" && !unrendered)
    }

    /// Drops the job `id` waits for, queued or not: its node was removed or parses with the
    /// update now.
    pub(super) fn forget_rich(&mut self, id: &str) -> Option<RichPending> {
        let pending = self.rich_pending.remove(id)?;
        self.rich_worker.cancel(id);
        Some(pending)
    }

    /// Before a frame: waits for the jobs it waits for (`RichPending::frame_waits`), ahead of
    /// the rest, then lands every result done.
    pub(super) fn land_rich(&mut self) {
        let waits: Vec<(String, u64)> = self
            .rich_pending
            .iter()
            .filter(|(_, pending)| pending.frame_waits)
            .filter_map(|(id, pending)| Some((id.clone(), pending.generation?)))
            .collect();
        if !waits.is_empty() {
            self.rich_worker.wait_for(&waits);
        }
        self.collect_rich();
    }

    /// Lands what the worker finished for the nodes' current sources. A result for an earlier
    /// source lands too when the node's source only grew since, so a node streamed faster than it
    /// parses keeps showing its stream, and its node still waits for its newest; one for a source
    /// replaced since is dropped. A parser's panic goes on once the rest have landed, as it did
    /// from the update that parsed the source before. True when a node changed.
    pub(crate) fn collect_rich(&mut self) -> bool {
        let mut changed = false;
        let mut panic = None;
        for done in self.rich_worker.take_done() {
            let current = self
                .rich_pending
                .get(&done.id)
                .and_then(|pending| pending.generation);
            let landed = self
                .rich_pending
                .get(&done.id)
                .map_or(0, |pending| pending.landed);
            let newest = current == Some(done.generation);
            let output = match done.output {
                Ok(output) => output,
                Err(payload) => {
                    // The node keeps what it holds; no frame waits for a result any more.
                    match self.rich_pending.get_mut(&done.id).filter(|_| newest) {
                        Some(pending) if pending.unrendered => pending.generation = None,
                        Some(_) => {
                            self.rich_pending.remove(&done.id);
                        }
                        None => {}
                    }
                    panic.get_or_insert(payload);
                    continue;
                }
            };
            let Some(entry) = self.entries.get_mut(&done.id) else {
                continue;
            };
            let grown_from = || {
                let now = match (&output, entry.node.kind.as_str()) {
                    (Output::Markdown(..), "markdown") => &entry.node.extra().source,
                    (Output::Code(_), "code")
                        if done.language.as_deref().unwrap_or("")
                            == entry.node.extra().language
                            && done.path.as_deref().unwrap_or("") == entry.node.extra().path =>
                    {
                        &entry.node.text
                    }
                    _ => return false,
                };
                now.starts_with(&done.source)
            };
            if newest {
                self.rich_pending.remove(&done.id);
            } else if current.is_some_and(|current| done.generation < current)
                && done.generation > landed
                && grown_from()
            {
                if let Some(pending) = self.rich_pending.get_mut(&done.id) {
                    pending.landed = done.generation;
                    pending.unrendered = false;
                }
            } else {
                continue;
            }
            match output {
                Output::Markdown(text, rich, change) => {
                    let rich = Arc::new(rich);
                    if let Some((from, first)) = change {
                        self.text
                            .note_markdown_change(entry.node.key, from, &rich, first);
                    }
                    entry.node.text = text;
                    entry.node.rich = Some(rich);
                }
                Output::Code(rich) => entry.node.rich = Some(Arc::new(rich)),
            }
            entry.measure_dirty = true;
            self.dirty_entries.insert(self.key_of(&done.id));
            if let Some(layout) = self.text.layouts.remove(&self.key_of(&done.id)) {
                // Bounded, should no frame come to free them (a hidden window).
                if self.text.retired.len() >= 20_000 {
                    self.text.retired.clear();
                }
                self.text.retired.push(layout);
            }
            self.dirty.text = true;
            self.dirty.layout = true;
            self.dirty.paint = true;
            self.highlight_dirty = true;
            self.mark_paint_changed(&done.id);
            changed = true;
        }
        if changed {
            self.rich_landed = true;
            // Once every result its target waited for has landed: once, ahead of newer requests
            // (which win), and only where the scroll is still where the request left it, so a
            // user who scrolled since keeps their place.
            let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.rich_scrolls)
                .into_iter()
                .partition(|(_, _, waits)| {
                    waits.iter().all(|(id, generation)| {
                        self.rich_pending.get(id).is_none_or(|pending| {
                            pending.generation.is_none() || pending.landed >= *generation
                        })
                    })
                });
            self.rich_scrolls = waiting;
            let held: Vec<_> = due
                .into_iter()
                .filter(|(request, reached, _)| {
                    self.entries.get(&request.0).is_some_and(|entry| {
                        (entry.scroll - reached).abs() < 0.5
                            || self
                                .scroll_animations
                                .get(&request.0)
                                .is_some_and(|animation| (animation.to - reached).abs() < 0.5)
                    })
                })
                .map(|(request, _, _)| request)
                .collect();
            self.rich_rescrolls += held.len();
            self.scroll_requests.splice(0..0, held);
        }
        if let Some(payload) = panic {
            std::panic::resume_unwind(payload);
        }
        changed
    }

    /// Before scroll requests apply: the new ones whose target holds a node with a result still
    /// to come, to apply once more when results land (`collect_rich`), so a scroll to the end
    /// reaches the end of the new content. A request applied again is not held again, and any
    /// request to a target replaces the one held for it.
    pub(super) fn rich_scrolls_to_hold(&mut self) -> Vec<ScrollRequest> {
        let again = std::mem::take(&mut self.rich_rescrolls).min(self.scroll_requests.len());
        let targets: Vec<String> = self
            .scroll_requests
            .iter()
            .map(|request| request.0.clone())
            .collect();
        self.rich_scrolls
            .retain(|(held, _, _)| !targets.contains(&held.0));
        if self.rich_pending.is_empty() {
            return Vec::new();
        }
        self.scroll_requests[again..]
            .iter()
            .filter(|request| !self.rich_pending_inside(&request.0).is_empty())
            .cloned()
            .collect()
    }

    /// After `requests` applied: holds each with the scroll it reached (or is animating to) and
    /// the nodes inside its target whose results it waits for.
    pub(super) fn hold_rich_scrolls(&mut self, requests: Vec<ScrollRequest>) {
        for request in requests {
            let Some(entry) = self.entries.get(&request.0) else {
                continue;
            };
            let reached = self
                .scroll_animations
                .get(&request.0)
                .map_or(entry.scroll, |animation| animation.to);
            let waits = self.rich_pending_inside(&request.0);
            self.rich_scrolls.retain(|(held, _, _)| held.0 != request.0);
            self.rich_scrolls.push((request, reached, waits));
        }
    }

    /// The nodes in `target` (itself included) that wait for a result, with its generation: a
    /// held scroll is due once that result, or a later one, has landed.
    fn rich_pending_inside(&self, target: &str) -> Vec<(String, u64)> {
        self.rich_pending
            .iter()
            .filter(|(id, pending)| {
                pending.generation.is_some() && {
                    let mut node = Some(id.as_str());
                    while let Some(id) = node.filter(|id| *id != target) {
                        node = self
                            .entries
                            .get(id)
                            .and_then(|entry| self.entries.parent_of(entry));
                    }
                    node.is_some()
                }
            })
            .filter_map(|(id, pending)| Some((id.clone(), pending.generation?)))
            .collect()
    }

    /// Whether results landed since the last call: what assistive technology sees changed.
    pub(crate) fn take_rich_landed(&mut self) -> bool {
        std::mem::take(&mut self.rich_landed)
    }

    /// Hidden or minimized: the worker drops its resumable parser states.
    pub(crate) fn release_rich_memory(&self) {
        self.rich_worker.release_memory();
    }

    /// Called from the worker when results wait to be taken (`collect_rich`).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn set_rich_notify(&self, notify: crate::image_loader::Notify) {
        self.rich_worker.set_notify(notify);
    }

    /// Waits until the worker has nothing queued or running; its results wait to be collected.
    #[cfg(test)]
    pub(crate) fn wait_rich_worker(&self) {
        self.rich_worker.wait_idle();
    }

    /// The nodes of the worker's results waiting to be collected.
    #[cfg(test)]
    pub(crate) fn rich_results_waiting(&self) -> Vec<String> {
        self.rich_worker.done_ids()
    }
}

#[cfg(test)]
mod tests {
    use super::markdown_ms;

    #[test]
    fn a_grown_markdown_source_costs_what_it_costs_scanned_from_scratch() {
        let source = "Intro\r\n```rust\nlet a = 1;\n```  \n    ```\n~~~~ txt\nbody ```\n~~~\n\
                      ``` not `a fence\n````\nstill code\n  ````\nprose é\n~~~\nopen to the end";
        for end in (0..=source.len()).filter(|end| source.is_char_boundary(*end)) {
            let grown = &source[..end];
            let whole = markdown_ms(grown, None);
            for start in (0..=end).filter(|start| source.is_char_boundary(*start)) {
                let (_, scan) = markdown_ms(&source[..start], None);
                let resumed = markdown_ms(grown, Some(scan));
                assert_eq!(resumed.0.to_bits(), whole.0.to_bits(), "{start}..{end}");
                assert_eq!(resumed.1, whole.1, "{start}..{end}");
            }
        }
    }
}
