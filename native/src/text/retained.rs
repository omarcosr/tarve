//! What TextEngine keeps per text across updates: dropping the state of texts gone from
//! the tree, and the shaped layouts of texts far offscreen (kept sizes answer layout).
use super::*;

impl TextEngine {
    pub fn retain(&mut self, mut keep: impl FnMut(NodeKey) -> bool) {
        self.layouts.retain(|id, _| keep(*id));
        self.measure_cache.retain(|id, _| keep(*id));
        self.markdown_lines.retain(|id, _| keep(*id));
        self.markdown_shaped.retain(|id, _| keep(*id));
        self.markdown_scroll.retain(|(id, _), _| keep(*id));
        self.markdown_changes.retain(|id, _| keep(*id));
        self.markdown_metrics.retain(|id, _| keep(*id));
        self.markdown_measured.retain(|id, _| keep(*id));
        self.markdown_block_widths.retain(|id, _| keep(*id));
        self.signatures
            .retain(|id, _| self.layouts.contains_key(id));
        self.alignments
            .retain(|id, _| self.layouts.contains_key(id));
        self.shaped_by.retain(|_, id| self.layouts.contains_key(id));
        self.diff_layouts.retain(|id, _| keep(*id));
        self.code_gutter_layouts.retain(|id, _| keep(*id));
        self.code_gutter_widths.retain(|id, _| keep(*id));
        self.code_gutter_styles.retain(|id, _| keep(*id));
        self.unwrapped_code.retain(|id| keep(*id));
        self.diff_column_widths.retain(|id, _| keep(*id));
        self.chunked.retain(|id, _| keep(*id));
        self.evicted.retain(|id, _| keep(*id));
        self.unshaped.retain(|id| keep(*id));
        self.drawn.retain(|id, _| keep(*id));
        self.unwrapped.retain(|id| keep(*id));
        self.prealigned.retain(|id| keep(*id));
        self.nowrap.retain(|id| keep(*id));
        self.clamps.retain(|id, _| keep(*id));
        self.truncated.retain(|id, _| keep(*id));
        self.upstream_hits.retain(|id, _| keep(*id));
        self.style_hashes.retain(|id, _| keep(*id));
        self.shadow_images.retain(|id, _| keep(*id));
        self.ink_images.retain(|id, _| keep(*id));
    }

    /// Drops the shared sizes (`shared_sizes`) of layouts no text holds any more.
    pub(crate) fn prune_shared_sizes(&mut self) {
        if !self.shared_sizes.is_empty() {
            self.shared_sizes
                .retain(|_, (layout, _, _)| layout.strong_count() > 0);
        }
    }

    /// What `retain` drops for one node gone from the tree (with its IME layout): a batch
    /// that removes a few nodes visits those, not every text.
    /// `kind` is the node's: only an input's or text area's IME layout, and only
    /// markdown's, code's and diffs' own state, are looked for.
    pub(crate) fn forget(&mut self, id: NodeKey, kind: NodeKind) {
        self.forget_key(id);
        if matches!(kind, NodeKind::Input | NodeKind::Textarea) {
            self.forget_key(id.ime());
        }
        match kind {
            NodeKind::Markdown => {
                self.markdown_lines.remove(&id);
                self.markdown_shaped.remove(&id);
                self.markdown_scroll
                    .retain(|(markdown, _), _| *markdown != id);
                self.markdown_changes.remove(&id);
                self.markdown_metrics.remove(&id);
                self.markdown_measured.remove(&id);
                self.markdown_block_widths.remove(&id);
            }
            NodeKind::Code | NodeKind::Diff => {
                self.diff_layouts.remove(&id);
                self.diff_column_widths.remove(&id);
                self.code_gutter_layouts.remove(&id);
                self.code_gutter_widths.remove(&id);
                self.code_gutter_styles.remove(&id);
                self.unwrapped_code.remove(&id);
            }
            _ => {}
        }
    }

    /// Gives `key` the signature its text is shaped with now. Equal texts stop looking for an
    /// earlier signature at `key` (`shaped_by`): a label changing every second would otherwise
    /// leave one entry per string it ever showed.
    pub(super) fn set_signature(&mut self, key: NodeKey, signature: (u64, u64)) {
        if let Some(previous) = self.signatures.insert(key, signature)
            && previous != signature
        {
            self.unshare(key, previous);
        }
    }

    /// The content `key` was prepared with, when it is kept under `id` (its signature's).
    pub(super) fn kept_content(&self, key: NodeKey, id: u64) -> Option<&str> {
        if let Some(shaped) = self.markdown_shaped.get(&key)
            && shaped.id == id
        {
            return Some(&shaped.content);
        }
        self.chunked
            .get(&key)
            .filter(|text| text.id == id)
            .map(|text| text.content.as_str())
    }

    /// Whether `key` was last prepared with this content (`hash` its `hash_text`) and style.
    pub(super) fn prepared_with(&self, key: NodeKey, content: &str, hash: u64, style: u64) -> bool {
        self.signatures.get(&key).is_some_and(|&(id, previous)| {
            previous == style
                && self
                    .kept_content(key, id)
                    .map_or(id == hash, |kept| kept == content)
        })
    }

    /// Drops the `shaped_by` entries of `signature` that point at `key`.
    fn unshare(&mut self, key: NodeKey, (content, style): (u64, u64)) {
        for button in [false, true] {
            let share = (content, style, button);
            if self.shaped_by.get(&share).is_some_and(|by| *by == key) {
                self.shaped_by.remove(&share);
            }
        }
    }

    /// Called once the frame is presented (`Tree::release_retired_text`): what it drops is freed
    /// there, never held for a later frame.
    fn forget_key(&mut self, key: NodeKey) {
        self.layouts.remove(&key);
        self.measure_cache.remove(&key);
        if let Some(signature) = self.signatures.remove(&key) {
            self.unshare(key, signature);
        }
        self.alignments.remove(&key);
        if !self.chunked.is_empty() {
            self.chunked.remove(&key);
        }
        if !self.evicted.is_empty() {
            self.evicted.remove(&key);
        }
        if !self.unshaped.is_empty() {
            self.unshaped.remove(&key);
        }
        self.drawn.remove(&key);
        self.unwrapped.remove(&key);
        self.prealigned.remove(&key);
        self.nowrap.remove(&key);
        self.clamps.remove(&key);
        self.truncated.remove(&key);
        self.upstream_hits.remove(&key);
        self.style_hashes.remove(&key);
        self.shadow_images.remove(&key);
        self.ink_images.remove(&key);
    }

    /// Whether anything is still kept for `id` (tests: a node gone leaves nothing behind).
    #[cfg(test)]
    pub(crate) fn remembers(&self, id: NodeKey) -> bool {
        self.layouts.contains_key(&id)
            || self.measure_cache.contains_key(&id)
            || self.signatures.contains_key(&id)
            || self.alignments.contains_key(&id)
            || self.evicted.contains_key(&id)
            || self.unshaped.contains(&id)
            || self.drawn.contains_key(&id)
            || self.unwrapped.contains(&id)
            || self.prealigned.contains(&id)
            || self.nowrap.contains(&id)
            || self.clamps.contains_key(&id)
            || self.truncated.contains_key(&id)
            || self.upstream_hits.contains_key(&id)
            || self.style_hashes.contains_key(&id)
            || self.shadow_images.contains_key(&id)
            || self.ink_images.contains_key(&id)
            || self.shaped_by.values().any(|by| *by == id)
    }

    /// Drops a plain text's layout, keeping its measured sizes and first baseline (`evicted`).
    /// The layout is shaped again when it is needed. False when there is none to drop.
    pub(crate) fn evict(&mut self, id: NodeKey) -> bool {
        let baseline = self.first_baseline(id);
        let Some(layout) = self.layouts.remove(&id) else {
            return false;
        };
        // The recent-shapes cache would keep it alive: dropped there too unless shared.
        if Arc::strong_count(&layout) == 2
            && let Some(&(content, style)) = self.signatures.get(&id)
        {
            for button in [false, true] {
                let key = (content, style, button);
                if self.recent.peek(&key).is_some_and(|recent| {
                    Arc::ptr_eq(recent, &layout) && Arc::strong_count(&layout) == 2
                }) {
                    self.recent.pop(&key);
                }
            }
        }
        drop(layout);
        self.drawn.remove(&id);
        self.unwrapped.remove(&id);
        self.prealigned.remove(&id);
        self.evicted.insert(id, baseline);
        true
    }

    /// A size `measure` would give without a layout: the cached one, if any.
    pub(crate) fn cached_size(&self, id: NodeKey, width: Option<f32>) -> Option<(f32, f32)> {
        let wrap = if self.nowrap.contains(&id) {
            None
        } else {
            width.map(|w| w.max(0.0))
        };
        let cache = self.measure_cache.get(&id)?;
        let key = wrap.map(f32::to_bits);
        if let Some((_, size)) = cache.sizes.iter().find(|(width, _)| *width == key) {
            return Some(*size);
        }
        match (wrap, cache.natural) {
            (Some(w), Some((natural, size))) if w >= natural => Some(size),
            (None, Some((_, size))) => Some(size),
            _ => None,
        }
    }

    /// The natural size `node`'s text was last shaped at, while it keeps the very style it
    /// was shaped in.
    pub(crate) fn size_in_shaped_style(&self, node: &Node) -> Option<(f32, f32)> {
        let (style, _) = self.style_hashes.get(&node.key)?;
        if !std::ptr::eq::<serde_json::Value>(&**style, &*node.style) {
            return None;
        }
        self.cached_size(node.key, None)
    }
}
