//! Layout inside layout boundaries (boxes whose size nothing inside them changes), text
//! changes left offscreen until a frame is presented, and shaped text given back far offscreen.
use super::*;

/// How long whole layouts in a row may leave far subtrees out before one lays them all out
/// (a resize going on for longer would never lay them out otherwise).
const MAX_DEFERRAL: std::time::Duration = std::time::Duration::from_millis(500);
/// The most nodes a subtree left out may hold: finishing one is a step of the idle work.
const MAX_DEFERRED_NODES: usize = 256;

/// Subtrees placed together (`place_in`) by parent: its window origin and the bounds the
/// subtrees under it add.
type Placements = HashMap<Option<NodeKey>, ((f64, f64), BoxRect)>;

/// Taffy's measure of the tree's leaves (`measure_leaf`), counting the calls. Every layout passes
/// this one type: taffy's layout code is compiled once, not once per caller.
pub(super) fn leaf_measure<'a>(
    text: &'a mut TextEngine,
    nodes: &'a Entries,
    images: &'a image_cache::ImageCache,
    videos: &'a HashMap<String, crate::video::VideoFrame>,
    measure_calls: &'a mut u64,
) -> impl FnMut(
    taffy::tree::LayoutInput,
    taffy::NodeId,
    Option<&mut NodeKey>,
    &taffy::Style,
    &mut taffy::InlineLayout,
) -> taffy::tree::LayoutOutput
+ 'a {
    move |inputs, _, context, style, inline| {
        *measure_calls += 1;
        measure_leaf(text, nodes, images, videos, inputs, context, style, inline)
    }
}

/// Whether any of a box's own lengths is a share of its parent's (a percentage or `calc`).
fn uses_percentages(style: &taffy::Style) -> bool {
    use taffy::MaybeResolve;
    fn share<T: MaybeResolve<Option<f32>, Option<f32>> + Copy>(value: T) -> bool {
        value.maybe_resolve(None, |_, _| 0.0).is_none()
            && value.maybe_resolve(Some(1.0), |_, _| 0.0).is_some()
    }
    share(style.size.width)
        || share(style.size.height)
        || share(style.min_size.width)
        || share(style.min_size.height)
        || share(style.max_size.width)
        || share(style.max_size.height)
        || share(style.flex_basis)
        || [
            style.margin.left,
            style.margin.right,
            style.margin.top,
            style.margin.bottom,
        ]
        .into_iter()
        .any(share)
        || [
            style.padding.left,
            style.padding.right,
            style.padding.top,
            style.padding.bottom,
        ]
        .into_iter()
        .any(share)
}

impl Tree {
    /// The one change is a plain text that a single-line flex column stretches across a width
    /// nothing inside sets (`stretched_across_fixed_width`), its old text on one line within
    /// that width at the height it was laid out at. Its handle, layout node, width and height:
    /// a new text within that width at that height keeps the box (`compute_layout`).
    pub(super) fn stretched_text_line(&self) -> Option<(NodeKey, NodeId, f32, f32)> {
        if self.dirty_entries.len() != 1 {
            return None;
        }
        let id = *self.dirty_entries.iter().next()?;
        let entry = self.entries.get(id)?;
        if !entry.measure_dirty
            || entry.layout_dirty
            || entry.structure_dirty
            || entry.node.kind != NodeKind::Text
            || entry.node.rich.is_some()
            || entry.node.extra().runs.is_some()
            || entry.node.extra().highlight.is_some()
            || entry.node.portal
            || !entry.children.is_empty()
            || entry.animates()
            || self.deferred_texts.contains(&id)
            || self.left_out(id).is_some()
            || self.baseline_above(id)
        {
            return None;
        }
        let parent = entry.parent?;
        let layout_id = entry.layout_id?;
        let style = self.layout.style(layout_id).ok()?;
        if style.display == Display::None
            || style.position != taffy::style::Position::Relative
            || style.aspect_ratio.is_some()
            || !style.flex_basis.is_auto()
            || !style.size.height.is_auto()
            || !style.min_size.height.is_auto()
            || !style.max_size.height.is_auto()
            || style.padding != Rect::zero()
            || style.border != Rect::zero()
            || style.margin != Rect::zero()
            || !self.stretched_across_fixed_width(style, parent)
        {
            return None;
        }
        let parent_box = self
            .layout
            .unrounded_layout(self.entries.get(parent)?.layout_id?);
        let laid = self.layout.unrounded_layout(layout_id);
        let (old_width, old_height) = self.text.size_in_shaped_style(&entry.node)?;
        let fixed_width = parent_box.content_box_width() - parent_box.scrollbar_size.width;
        (fixed_width > 0.0
            && fixed_width == laid.size.width
            && old_width <= fixed_width
            && old_height == laid.size.height)
            .then_some((id, layout_id, fixed_width, old_height))
    }

    /// Texts whose new content measures exactly as the box they have (a counter going from
    /// "12" to "13" in tabular digits) need no layout: they keep their box. Only single words
    /// laid out at their natural size qualify, whose min- and max-content are that size, so
    /// no line of the flex algorithm can come out differently. `pending`: the changes this
    /// layout takes (`mark_dirty_paths_pending`).
    pub(super) fn settle_same_size_texts(&mut self, pending: &[NodeKey]) {
        let (entries, text, layout) = (&mut self.entries, &mut self.text, &self.layout);
        for &id in pending {
            let Some(entry) = entries.get_mut(id) else {
                continue;
            };
            let candidate =
                entry.measure_dirty
                    && !entry.layout_dirty
                    && !entry.structure_dirty
                    && entry.node.kind == NodeKind::Text
                    && entry.node.rich.is_none()
                    && entry.node.extra().runs.is_none()
                    && !entry.node.text.is_empty()
                    && entry.node.text.chars().all(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, '.' | ',' | ':' | '%' | '#')
                    });
            let Some(layout_id) = entry.layout_id.filter(|_| candidate) else {
                continue;
            };
            let (width, height) = text.measure(id, None);
            let laid = layout.unrounded_layout(layout_id).size;
            if (width - laid.width.ceil()).abs() < 0.01
                && (height - laid.height.ceil()).abs() < 0.01
                && (laid.width - laid.width.ceil()).abs() < 0.01
                && (laid.height - laid.height.ceil()).abs() < 0.01
            {
                entry.measure_dirty = false;
            }
        }
    }

    /// A box with a fixed size, inside a flex container: its parent sizes and places it the
    /// same whatever it holds, so a change inside it needs no layout outside it.
    pub(super) fn layout_boundary(&self, id: NodeKey) -> bool {
        let entry = &self.entries[id];
        if entry.layout_dirty || entry.structure_dirty || entry.measure_dirty {
            return false;
        }
        let (Some(layout_id), Some(parent)) = (entry.layout_id, entry.parent) else {
            return false;
        };
        let Some(parent_layout) = self.entries.get(parent).and_then(|parent| parent.layout_id)
        else {
            return false;
        };
        let (Ok(style), Ok(parent_style)) = (
            self.layout.style(layout_id),
            self.layout.style(parent_layout),
        ) else {
            return false;
        };
        let Some(height) = style.size.height.into_option() else {
            return false;
        };
        // No width of its own: a column stretching it across a width its content cannot change
        // (a list row of fixed height) places and sizes it the same too.
        let width = style.size.width.into_option();
        if width.is_none() && !self.stretched_across_fixed_width(style, parent) {
            return false;
        }
        // Block parents collapse a first child's margin through it; baseline alignment and
        // min/max sizes read its content. A flex basis of its own would size it instead of
        // its height, down to its content.
        if !style.flex_basis.is_auto()
            || parent_style.display != Display::Flex
            || style.display == Display::None
            || style.box_sizing != BoxSizing::BorderBox
            || style.aspect_ratio.is_some()
            || !(style.min_size.width.is_auto()
                && style.min_size.height.is_auto()
                && style.max_size.width.is_auto()
                && style.max_size.height.is_auto())
            || parent_style
                .align_items
                .is_some_and(|align| align.keyword == taffy::AlignItemsKeyword::Baseline)
            || style
                .align_self
                .is_some_and(|align| align.keyword == taffy::AlignItemsKeyword::Baseline)
        {
            return false;
        }
        // It came out at its specified size: neither grown nor shrunk by its line.
        let size = self.layout.unrounded_layout(layout_id).size;
        width.is_none_or(|width| size.width == width) && size.height == height
    }

    /// A text field (`input`, `textarea`) that its flex parent sizes and places from its style
    /// alone, never measuring its text: a definite width and height, a definite minimum along
    /// the parent's axis (the automatic one reads the text), in flow, no baseline alignment on
    /// it or above.
    /// A new value lays it out alone (`compute_within_boundaries`), its text kept inside it
    /// (`overflow_inside`).
    pub(super) fn fixed_field(&self, id: NodeKey) -> bool {
        use taffy::style::FlexDirection;
        let entry = &self.entries[id];
        if !matches!(entry.node.kind, NodeKind::Input | NodeKind::Textarea)
            || entry.layout_dirty
            || entry.structure_dirty
        {
            return false;
        }
        let (Some(layout_id), Some(parent)) = (entry.layout_id, entry.parent) else {
            return false;
        };
        let Some(parent_layout) = self.entries.get(parent).and_then(|parent| parent.layout_id)
        else {
            return false;
        };
        let (Ok(style), Ok(parent_style)) = (
            self.layout.style(layout_id),
            self.layout.style(parent_layout),
        ) else {
            return false;
        };
        let main_min = if matches!(
            parent_style.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        ) {
            style.min_size.height
        } else {
            style.min_size.width
        };
        self.layout.child_count(layout_id) == 0
            && parent_style.display == Display::Flex
            && style.position == taffy::style::Position::Relative
            && style.size.width.into_option().is_some()
            && style.size.height.into_option().is_some()
            && matches!(
                main_min.expand(),
                taffy::style::ExpandedLengthPercentageAuto::Length(_)
            )
            && (style.flex_basis.is_auto() || style.flex_basis.into_option().is_some())
            // A flex box's baseline is its first item's: any box aligned by baseline above reads the field's text.
            && !self.baseline_above(id)
    }

    /// What `id` holds reaches no further than its own box (as last laid out): its parent's
    /// scrollable overflow reads its box alone.
    fn overflow_inside(&self, id: NodeKey) -> bool {
        let Some(layout_id) = self.entries[id].layout_id else {
            return false;
        };
        let layout = self.layout.unrounded_layout(layout_id);
        let overflow = layout.scrollable_overflow_rect;
        overflow.left >= 0.0
            && overflow.top >= 0.0
            && overflow.right <= layout.size.width
            && overflow.bottom <= layout.size.height
    }

    /// What `id` adds to its parent's scrollable overflow (as last laid out) is its own box
    /// alone: it is a scroll container or clips, or what it holds stays inside it on the axes
    /// it lets overflow (`compute_scrollable_overflow_contribution`).
    fn overflow_kept(&self, id: NodeKey) -> bool {
        use taffy::style::Overflow;
        let Some(layout_id) = self.entries[id].layout_id else {
            return false;
        };
        let Ok(style) = self.layout.style(layout_id) else {
            return false;
        };
        let layout = self.layout.unrounded_layout(layout_id);
        let overflow = layout.scrollable_overflow_rect;
        let spills = !(style.overflow.x.is_scroll_container()
            || style.overflow.y.is_scroll_container()
            || style.contain.contains_scrollable_overflow());
        (!spills
            || style.overflow.x != Overflow::Visible
            || (overflow.left >= 0.0 && overflow.right <= layout.size.width))
            && (!spills
                || style.overflow.y != Overflow::Visible
                || (overflow.top >= 0.0 && overflow.bottom <= layout.size.height))
    }

    /// The boxes of `id` and everything it holds, as last laid out.
    fn subtree_extent(&self, id: NodeKey) -> BoxRect {
        let mut extent = self.entries[id].rect;
        let mut stack: Vec<NodeKey> = self.entries[id].children.clone();
        while let Some(current) = stack.pop() {
            let entry = &self.entries[current];
            extent = extent.union(entry.rect);
            stack.extend(&entry.children);
        }
        extent
    }

    /// Whether `extent` lies within `parent`'s box.
    fn inside(&self, extent: BoxRect, parent: NodeKey) -> bool {
        let parent = self.entries[parent].rect;
        extent.x0 >= parent.x0 - 0.5
            && extent.y0 >= parent.y0 - 0.5
            && extent.x1 <= parent.x1 + 0.5
            && extent.y1 <= parent.y1 + 0.5
    }

    /// `child` is absolutely positioned in `parent`, which nothing changed itself: out of flow,
    /// the child sizes and places nothing else in it, so `parent` lays out at the size it has
    /// (a counter in a card's corner changing every tick).
    pub(super) fn holds_absolute(&self, parent: NodeKey, child: NodeKey) -> bool {
        let (Some(parent), Some(child)) = (self.entries.get(parent), self.entries.get(child))
        else {
            return false;
        };
        // Styled as the last layout saw them: the child's position is that layout's.
        if parent.layout_dirty
            || parent.structure_dirty
            || parent.measure_dirty
            || child.layout_dirty
        {
            return false;
        }
        // A scroll area's extent reads where what it holds reaches.
        if matches!(
            parent.node.kind,
            NodeKind::Scroll | NodeKind::Textarea | NodeKind::Code
        ) {
            return false;
        }
        let (Some(parent_layout), Some(child_layout)) = (parent.layout_id, child.layout_id) else {
            return false;
        };
        // Laid out on its own, the parent has a definite size: a share of it that a whole
        // layout would resolve against an indefinite one (a `height: 50%` child of a box of
        // automatic height) would come out otherwise.
        let in_flow_shares = parent.children.iter().any(|sibling| {
            self.entries
                .get(sibling)
                .and_then(|entry| entry.layout_id)
                .and_then(|layout_id| self.layout.style(layout_id).ok())
                .is_none_or(|style| {
                    style.position != taffy::style::Position::Absolute && uses_percentages(style)
                })
        });
        !in_flow_shares
            && self.layout.style(parent_layout).is_ok()
            && self
                .layout
                .style(child_layout)
                .is_ok_and(|style| style.position == taffy::style::Position::Absolute)
    }

    /// A box in flow with an automatic width that a single-line flex column `parent` stretches
    /// across itself, where the column's own width depends on nothing it holds (see
    /// `width_independent`). Taffy sizes an absolutely positioned one to its content instead.
    pub(super) fn stretched_across_fixed_width(
        &self,
        style: &taffy::Style,
        parent: NodeKey,
    ) -> bool {
        let Some(parent_style) = self
            .entries
            .get(parent)
            .and_then(|entry| entry.layout_id)
            .and_then(|layout_id| self.layout.style(layout_id).ok())
        else {
            return false;
        };
        let stretched = style
            .align_self
            .or(parent_style.align_items)
            .is_none_or(|align| align.keyword == taffy::AlignItemsKeyword::Stretch);
        parent_style.display == Display::Flex
            && matches!(
                parent_style.flex_direction,
                taffy::FlexDirection::Column | taffy::FlexDirection::ColumnReverse
            )
            && parent_style.flex_wrap == taffy::FlexWrap::NoWrap
            && stretched
            && style.position == taffy::style::Position::Relative
            && style.size.width.is_auto()
            && style.min_size.width.is_auto()
            && style.max_size.width.is_auto()
            && !style.margin.left.is_auto()
            && !style.margin.right.is_auto()
            && self.width_independent(parent)
    }

    /// The width of `id` follows from the window and fixed widths alone, never from content:
    /// a fixed width no flex row shrinks, the window itself, or a box stretched across such a
    /// column.
    pub(super) fn width_independent(&self, id: NodeKey) -> bool {
        if let Some(known) = self
            .width_independent_memo
            .borrow()
            .as_ref()
            .and_then(|memo| memo.get(&id).copied())
        {
            return known;
        }
        let independent = self.width_independent_uncached(id);
        if let Some(memo) = self.width_independent_memo.borrow_mut().as_mut() {
            memo.insert(id, independent);
        }
        independent
    }

    pub(super) fn width_independent_uncached(&self, id: NodeKey) -> bool {
        let Some(entry) = self.entries.get(id) else {
            return false;
        };
        let Some(style) = entry
            .layout_id
            .and_then(|layout_id| self.layout.style(layout_id).ok())
        else {
            return false;
        };
        if let Some(width) = style.size.width.into_option()
            && style.min_size.width.is_auto()
            && style.max_size.width.is_auto()
        {
            // A flex row that may shrink it stops at its automatic minimum, read from its
            // content, unless it cannot shrink below its width (Taffy's `fixed_main`) or clips
            // along the row (a minimum of 0).
            let fixed = style.position == taffy::style::Position::Absolute
                || style.overflow.x.is_scroll_container()
                || (style.flex_shrink == 0.0
                    && (style.flex_basis.is_auto()
                        || style
                            .flex_basis
                            .into_option()
                            .is_some_and(|basis| basis >= width)));
            let in_row = entry.parent.is_some_and(|parent| {
                self.entries
                    .get(parent)
                    .and_then(|parent| parent.layout_id)
                    .and_then(|layout_id| self.layout.style(layout_id).ok())
                    .is_none_or(|parent_style| {
                        parent_style.display == Display::Flex
                            && matches!(
                                parent_style.flex_direction,
                                taffy::FlexDirection::Row | taffy::FlexDirection::RowReverse
                            )
                    })
            });
            return fixed || !in_row;
        }
        match entry.parent {
            None => true,
            Some(parent) => self.stretched_across_fixed_width(style, parent),
        }
    }

    /// When the only layout changes are nodes moved by their insets alone (`inset_only`), places
    /// each where its container's layout would (`TaffyTree::move_absolute`: an absolute box in a
    /// flex container that clips it) and lays out nothing else, the frame of an animation of
    /// absolutely positioned boxes. False, having placed nothing for good, when anything else
    /// needs layout or a node is not such a case: the full layout follows.
    pub(super) fn move_placed_nodes(&mut self) -> Result<bool, String> {
        if !self.deferred_texts.is_empty() || !self.deferred_subtrees.is_empty() {
            return Ok(false);
        }
        // Per moved node its handle, layout node, insets and parent (an index in `parents`).
        let mut moved: Vec<(NodeKey, NodeId, Rect<LengthPercentageAuto>, usize)> = Vec::new();
        let mut parents: Vec<NodeKey> = Vec::new();
        for &id in &self.dirty_entries {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            if entry.structure_dirty || entry.measure_dirty || entry.layout_id.is_none() {
                return Ok(false);
            }
            if !entry.layout_dirty {
                continue;
            }
            let (Some(layout_id), Some(parent)) = (entry.layout_id, entry.parent) else {
                return Ok(false);
            };
            if !entry.inset_only
                || entry.animates()
                || entry.node.kind == NodeKind::Titlebar
                || entry.node.portal
            {
                return Ok(false);
            }
            // A clipping parent: nothing outside it bounds or scrolls by where its children are.
            if parents.last() != Some(&parent) {
                let parent_node = &self.entries[parent].node;
                if !clips_overflow(parent_node) || parent_node.extra().virtual_list.is_some() {
                    return Ok(false);
                }
                parents.push(parent);
            }
            // A `size` event carries the position, and a virtual list measures its rows in a full layout.
            if entry.node.report_size || entry.node.extra().virtual_list.is_some() {
                return Ok(false);
            }
            // A portal inside paints at the top level, out of the moved box's paint.
            let index = &self.index;
            if !(index.report_sizes.is_empty()
                && index.virtual_lists.is_empty()
                && index.portals.is_empty())
            {
                let mut stack: Vec<NodeKey> = entry.children.clone();
                while let Some(current) = stack.pop() {
                    let inside = &self.entries[current];
                    if inside.node.report_size
                        || inside.node.extra().virtual_list.is_some()
                        || inside.node.portal
                    {
                        return Ok(false);
                    }
                    stack.extend(&inside.children);
                }
            }
            let style = &entry.node.style;
            let inset = Rect {
                top: limit(style.at(StyleKey::Top)),
                right: limit(style.at(StyleKey::Right)),
                bottom: limit(style.at(StyleKey::Bottom)),
                left: limit(style.at(StyleKey::Left)),
            };
            moved.push((id, layout_id, inset, parents.len() - 1));
        }
        if moved.is_empty() {
            return Ok(false);
        }
        for (_, layout_id, inset, _) in &moved {
            if !self.layout.move_absolute(*layout_id, *inset) {
                return Ok(false);
            }
        }
        // Placed without their ancestors' bounds.
        self.positions_stale = true;
        let mut origins: Vec<Option<(f64, f64)>> = vec![None; parents.len()];
        let mut parent_moved = vec![false; parents.len()];
        let mut before: Vec<(NodeKey, BoxRect)> = Vec::new();
        for (id, _, _, parent) in moved {
            let origin = match origins[parent] {
                Some(origin) => origin,
                None => {
                    let origin = self.children_origin(Some(parents[parent]))?;
                    origins[parent] = Some(origin);
                    origin
                }
            };
            let entry = &self.entries[id];
            let was = entry.rect;
            before.clear();
            let mut stack: Vec<NodeKey> = entry.children.clone();
            while let Some(current) = stack.pop() {
                let inside = &self.entries[current];
                before.push((current, inside.rect));
                stack.extend(&inside.children);
            }
            self.positions(id, origin)?;
            // Rounded from where each lands, a box inside can shift a pixel against its parent.
            let now = self.entries[id].rect;
            let by = now.origin() - was.origin();
            let rigid = now.size() == was.size()
                && before.iter().all(|&(inside, rect)| {
                    let rect = rect + by;
                    self.entries[inside].rect == rect
                });
            // A box holding nothing paints by its own rect alone: of another size, it is no
            // longer found under its paint key, and paints again without counting as changed.
            if !rigid && !before.is_empty() {
                self.mark_paint_changed(id);
            } else if now != was {
                self.paint_moved.push(id);
                if !std::mem::replace(&mut parent_moved[parent], true) {
                    self.paint_moved_parents.push(parents[parent]);
                }
            }
        }
        // Frames laid out and never painted (a parked window) keep no list of all their moves:
        // the next paint paints everything.
        if self.paint_moved.len() > self.entries.len() {
            self.paint_moved.clear();
            self.paint_moved_parents.clear();
            self.paint_changed.clear();
            self.paint_changed_most = true;
        }
        // Every entry that needed layout is one of them.
        for id in std::mem::take(&mut self.dirty_entries) {
            if let Some(entry) = self.entries.get_mut(id) {
                entry.layout_dirty = false;
                entry.inset_only = false;
            }
        }
        self.ensure_focused_textarea_caret_visible();
        self.resolve_highlights();
        self.highlight_dirty = false;
        Ok(true)
    }

    /// Lays out again only inside the layout boundaries that hold every change (see
    /// `layout_boundary`), when there are such. False when the tree needs a full layout.
    /// `pending`: the changes this layout takes (`mark_dirty_paths_pending`), marked.
    pub(super) fn compute_within_boundaries(
        &mut self,
        pending: &[NodeKey],
    ) -> Result<bool, String> {
        // Rows of one list ask `width_independent` about the same column: once per pass.
        *self.width_independent_memo.borrow_mut() = Some(HashMap::default());
        let result = self.compute_within_boundaries_memoized(pending);
        *self.width_independent_memo.borrow_mut() = None;
        result
    }

    pub(super) fn compute_within_boundaries_memoized(
        &mut self,
        pending: &[NodeKey],
    ) -> Result<bool, String> {
        let mut boundaries: Vec<NodeKey> = Vec::new();
        let mut seen: HashSet<NodeKey> = HashSet::default();
        // Absolutely placed boxes whose parent lays out as a boundary, with that parent.
        let mut placed: Vec<(NodeKey, NodeKey)> = Vec::new();
        // Size reports and virtual lists read every box after a layout (`settle_within`): such a
        // tree lays out within boundaries only where a whole layout would change nothing outside
        // them, and nothing is placed by its insets. Every box outside them must stay what the
        // whole layout's `positions` would make of it: not when one may not be that already
        // (`positions_stale`), a portal is placed against what lies outside it
        // (`layout_origin`), a scroll area would snap to its end (`follow_tail_snaps`), or the
        // focused textarea's scroll would be clamped (`focused_textarea_scroll_moves`).
        let reads_boxes =
            !self.index.virtual_lists.is_empty() || !self.index.report_sizes.is_empty();
        if reads_boxes
            && (self.positions_stale
                || !self.index.portals.is_empty()
                || self.follow_tail_snaps()
                || self.focused_textarea_scroll_moves())
        {
            return Ok(false);
        }
        for &id in pending {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            // Texts left for after the frame (`defer_offscreen_texts`) are not pending.
            if !(entry.layout_dirty
                || entry.structure_dirty
                || entry.measure_dirty
                || entry.layout_id.is_none())
            {
                continue;
            }
            if self.fixed_field(id) {
                // Inside a subtree the last layout left out: the whole tree lays out.
                if self.left_out(id).is_some() {
                    return Ok(false);
                }
                if seen.insert(id) {
                    boundaries.push(id);
                }
                continue;
            }
            let mut inner = id;
            let mut ancestor = entry.parent;
            let found = loop {
                let Some(candidate) = ancestor else {
                    return Ok(false);
                };
                // Inside a subtree the last layout left out, which a change may resize: the whole
                // tree lays out (`deferrable`).
                if self.entries[candidate].layout_deferred {
                    return Ok(false);
                }
                if self.layout_boundary(candidate) {
                    break candidate;
                }
                if self.holds_absolute(candidate, inner) {
                    // Where it and all it holds reached before: inside the parent, it added
                    // nothing to what the parent's ancestors scroll or clip.
                    if !self.inside(self.subtree_extent(inner), candidate) {
                        return Ok(false);
                    }
                    placed.push((inner, candidate));
                    break candidate;
                }
                inner = candidate;
                ancestor = self.entries[candidate].parent;
            };
            if seen.insert(found) {
                boundaries.push(found);
            }
        }
        // A deferred boundary inside one that lays out now would lay out with stale texts:
        // nothing is deferred then. A list's deferred rows share their ancestors: each is
        // walked once.
        let memo = self.deferred_boundaries.len() > 1;
        let mut outside: HashSet<NodeKey> = HashSet::default();
        let mut walked: Vec<NodeKey> = Vec::new();
        let deferred_inside = self.deferred_boundaries.iter().any(|&id| {
            walked.clear();
            let mut ancestor = Some(id);
            while let Some(candidate) = ancestor {
                if seen.contains(&candidate) {
                    return true;
                }
                if memo {
                    if outside.contains(&candidate) {
                        break;
                    }
                    walked.push(candidate);
                }
                ancestor = self.entries[candidate].parent;
            }
            outside.extend(walked.iter().copied());
            false
        });
        if deferred_inside {
            for id in self.prepare_deferred_texts() {
                if seen.insert(id) {
                    boundaries.push(id);
                }
            }
        }
        // Nothing an entry records needs layout (texts that kept their size, say): done.
        if boundaries.is_empty() {
            self.settle_within(reads_boxes);
            return Ok(true);
        }
        // A boundary inside another one is laid out with it.
        let boundaries: Vec<NodeKey> = boundaries
            .into_iter()
            .filter(|&id| {
                let mut ancestor = self.entries[id].parent;
                while let Some(candidate) = ancestor {
                    if seen.contains(&candidate) {
                        return false;
                    }
                    ancestor = self.entries[candidate].parent;
                }
                true
            })
            .collect();
        // What a boundary's insides overflow reaches what its ancestors scroll, and its first
        // baseline the boxes aligned by it, only in a whole layout: before this layout and
        // after it (`lay_out_boundaries`), neither may. A subtree left out above one keeps
        // its bounds as it was (`positions`).
        let any_left_out = !self.deferred_subtrees.is_empty();
        if reads_boxes
            && (!placed.is_empty()
                || boundaries.iter().any(|&id| {
                    !self.overflow_kept(id)
                        || self.baseline_above(id)
                        || (any_left_out && self.left_out(id).is_some())
                }))
        {
            return Ok(false);
        }
        // Marked by the layout calling this (`compute_layout`); none holds another.
        if !self.lay_out_boundaries(&boundaries, true, reads_boxes)? {
            return Ok(false);
        }
        // Out of flow, such a box moves nothing in its parent, but one now reaching past the
        // parent, itself or what it holds, may widen what an ancestor scrolls or clips: a whole
        // layout settles that.
        if placed
            .iter()
            .any(|&(inner, parent)| !self.inside(self.subtree_extent(inner), parent))
        {
            self.dirty.full = true;
            return Ok(false);
        }
        self.settle_within(reads_boxes);
        Ok(true)
    }

    /// After a layout within boundaries, what a whole layout does once every box is placed
    /// (`compute_layout`), with the boxes it would have placed: virtual lists keep their
    /// anchors and measure their rows, and size reports go out (`reads_boxes`, a tree with
    /// either).
    fn settle_within(&mut self, reads_boxes: bool) {
        if reads_boxes {
            self.restore_virtual_anchors();
            self.measure_virtual_rows();
            self.refresh_virtual_anchors();
        }
        self.ensure_focused_textarea_caret_visible();
        if reads_boxes {
            self.report_sizes();
        }
        self.resolve_highlights();
        self.highlight_dirty = false;
    }

    /// Whether a whole layout would move a scroll area that follows its end (`followTail`) to
    /// that end, left within half a pixel of it (`positions`).
    fn follow_tail_snaps(&self) -> bool {
        self.index.pins.iter().any(|id| {
            self.entries.get(id).is_some_and(|entry| {
                let node = &entry.node;
                let follows = node.follow_tail
                    && ((node.kind == NodeKind::Scroll && node.extra().virtual_list.is_none())
                        || node.kind == NodeKind::Textarea);
                follows
                    && if node.scroll_orientation == ScrollOrientation::Horizontal {
                        entry.scroll_x >= entry.scroll_max_x - 0.5
                            && entry.scroll_x != entry.scroll_max_x
                    } else {
                        entry.scroll >= entry.scroll_max - 0.5 && entry.scroll != entry.scroll_max
                    }
            })
        })
    }

    /// Whether a whole layout's `positions` would move the focused textarea's scroll. Its edit
    /// layout (`ensure_focused_textarea_caret_visible`, with an IME preedit) can leave the scroll
    /// past the end `positions` measures, which a whole layout clamps, and reports when the
    /// textarea follows its end.
    fn focused_textarea_scroll_moves(&mut self) -> bool {
        let Some(key) = self.focused.as_deref().and_then(|id| self.entries.key(id)) else {
            return false;
        };
        let entry = &self.entries[key];
        if entry.node.kind != NodeKind::Textarea || entry.layout_id.is_none() {
            return false;
        }
        let (width, height) = textarea_viewport(&entry.node, entry.rect);
        let (scroll, max) = (entry.scroll, entry.scroll_max);
        let at_end = entry.node.follow_tail
            && entry.node.scroll_orientation != ScrollOrientation::Horizontal
            && scroll >= max - 0.5;
        let next_max = (self.text.measure(key, Some(width)).1 as f64 - height).max(0.0);
        let next = if at_end { next_max } else { scroll }.clamp(0.0, next_max);
        (next - scroll).abs() > 1e-6
    }

    /// Shapes the texts that changed for the layout to come, many at once on the shaping workers
    /// (`TextEngine::prepare_dirty`). New plain texts of a window's frame wait unshaped until its
    /// layout shows whether they lie in a subtree it leaves out (`shape_unshaped`).
    /// `pending`: the changes this layout takes (`mark_dirty_paths_pending`).
    pub(super) fn prepare_dirty_texts(&mut self, pending: &[NodeKey]) {
        let later = self.defer_offscreen && self.static_selection.is_none();
        let focused = self.focused.as_deref().and_then(|id| self.entries.key(id));
        let shape_later = |entry: &Entry| {
            later
                && entry.layout_id.is_none()
                && Some(entry.node.key) != focused
                && matches!(entry.node.kind, NodeKind::Text | NodeKind::Button)
                && entry.node.rich.is_none()
                && entry.node.extra().runs.is_none()
                && entry.node.extra().highlight.is_none()
        };
        let dirty = pending
            .iter()
            .filter_map(|&key| self.entries.get(key))
            .filter(|entry| entry.measure_dirty);
        if later {
            self.text.unshaped.extend(
                dirty
                    .clone()
                    .filter(|entry| shape_later(entry))
                    .map(|entry| entry.node.key),
            );
        }
        self.text.prepare_dirty(
            dirty
                .filter(|entry| !shape_later(entry))
                .map(|entry| &*entry.node),
        );
    }

    /// New texts wait unshaped (`TextEngine::unshaped`) while nothing measures them: a subtree
    /// left out whose box its parent sizes without its content holds them (`defer_new_subtrees`,
    /// `sized_alone`), and a layout reaching one shapes it then. The others, which the layout
    /// measures, are shaped here together (on the shaping workers), or all of them (`all`)
    /// before every subtree lays out.
    pub(super) fn shape_unshaped(&mut self, all: bool) {
        if self.text.unshaped.is_empty() {
            return;
        }
        let check = !all && !self.deferred_subtrees.is_empty();
        let mut alone: HashMap<NodeKey, bool> = HashMap::default();
        let keys: Vec<NodeKey> = self
            .text
            .unshaped
            .iter()
            .copied()
            .filter(|&key| {
                !check
                    || self.left_out(key).is_none_or(|subtree| {
                        !*alone
                            .entry(subtree)
                            .or_insert_with(|| self.sized_alone(subtree))
                    })
            })
            .collect();
        let (text, entries) = (&mut self.text, &self.entries);
        text.prepare_dirty(
            keys.iter()
                .filter_map(|&key| entries.get(key))
                .map(|entry| &*entry.node),
        );
    }

    /// Shapes together the unshaped texts of the subtrees left out among `subtrees`, before
    /// they lay out.
    fn shape_unshaped_in(&mut self, subtrees: &[NodeKey]) {
        if self.text.unshaped.is_empty() || subtrees.is_empty() {
            return;
        }
        let subtrees: HashSet<NodeKey> = subtrees.iter().copied().collect();
        let keys: Vec<NodeKey> = self
            .text
            .unshaped
            .iter()
            .copied()
            .filter(|&key| self.left_out(key).is_some_and(|at| subtrees.contains(&at)))
            .collect();
        let (text, entries) = (&mut self.text, &self.entries);
        text.prepare_dirty(
            keys.iter()
                .filter_map(|&key| entries.get(key))
                .map(|entry| &*entry.node),
        );
    }

    /// The subtree left out (`layout_deferred`) holding `id`, if one does.
    fn left_out(&self, id: NodeKey) -> Option<NodeKey> {
        let mut current = self.entries.get(id).and_then(|entry| entry.parent);
        while let Some(node) = current {
            let entry = &self.entries[node];
            if entry.layout_deferred {
                return Some(node);
            }
            current = entry.parent;
        }
        None
    }

    /// Whether the flex parent of `id` sizes it from its style alone, reading nothing inside:
    /// a length along the parent's axis, and across it a size or a stretch to the line.
    /// (A guess: a text it does measure is shaped when measured, `measure_leaf`.)
    fn sized_alone(&self, id: NodeKey) -> bool {
        use taffy::style::FlexDirection;
        let Some(entry) = self.entries.get(id) else {
            return false;
        };
        let parent = entry
            .parent
            .and_then(|parent| self.entries.get(parent))
            .and_then(|parent| parent.layout_id);
        let (Some(Ok(style)), Some(Ok(parent_style))) = (
            entry
                .layout_id
                .map(|layout_id| self.layout.style(layout_id)),
            parent.map(|layout_id| self.layout.style(layout_id)),
        ) else {
            return false;
        };
        let column = matches!(
            parent_style.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        );
        let (main, cross) = if column {
            (style.size.height, style.size.width)
        } else {
            (style.size.width, style.size.height)
        };
        let stretch = |align: Option<taffy::AlignItems>| {
            align.is_none_or(|align| align.keyword == taffy::AlignItemsKeyword::Stretch)
        };
        let stretched = (cross.is_auto() || cross.is_stretch())
            && stretch(style.align_self)
            && stretch(parent_style.align_items);
        // Across, a percentage too: of the line it is in, which its parent sizes.
        let given = !(cross.is_auto() || cross.is_content() || cross.is_sizing_keyword());
        main.into_option().is_some()
            && (style.flex_basis.is_auto() || style.flex_basis.into_option().is_some())
            && (given || stretched)
    }

    /// Lays out each boundary's subtree at the size it has and places it; false (nothing
    /// placed) when one came out at another size, and the whole tree has to lay out.
    /// A build goes only into marked subtrees: what changed since the last layout (a node
    /// created inside a boundary) is marked before it (`mark_dirty_paths`). `disjoint`: no
    /// boundary holds another. `contained`: as a whole layout, what each one adds to what its
    /// ancestors scroll stays its own box (`overflow_kept`, false otherwise), and the scrolls
    /// placing them reports come in document order.
    pub(super) fn lay_out_boundaries(
        &mut self,
        boundaries: &[NodeKey],
        disjoint: bool,
        contained: bool,
    ) -> Result<bool, String> {
        self.shape_unshaped(false);
        for &id in boundaries {
            // A field's text reaching past its box reaches what its ancestors scroll, which only
            // a whole layout updates: before this layout and after it, it stays inside.
            let field = self.fixed_field(id);
            if field && !self.overflow_inside(id) {
                return Ok(false);
            }
            let layout_id = self.build_layout(id, None)?;
            let text = &mut self.text;
            let nodes = &self.entries;
            let images = &self.images;
            let videos = &self.video_frames;
            let measure_calls = &mut self.measure_calls;
            let same_size = self
                .layout
                .compute_subtree_layout_with_measure(
                    layout_id,
                    leaf_measure(text, nodes, images, videos, measure_calls),
                )
                .map_err(|e| e.to_string())?;
            if !same_size
                || (field && !self.overflow_inside(id))
                || (contained && !self.overflow_kept(id))
            {
                return Ok(false);
            }
        }
        let together = disjoint && boundaries.len() > 1 && self.places_together();
        let was: Vec<BoxRect> = if contained {
            boundaries
                .iter()
                .map(|&id| self.entries[id].bounds)
                .collect()
        } else {
            Vec::new()
        };
        let mut placements = Placements::default();
        // Each boundary whose placing reported scrolls (`positions`), where its reports start.
        let mut reports: Vec<(NodeKey, usize)> = Vec::new();
        for &id in boundaries {
            self.mark_paint_changed(id);
            let start = self.pending_layout_events.len();
            if together {
                self.place_in(id, &mut placements)?;
            } else {
                let bounds = self.place_subtree(id)?;
                if !contained {
                    // Ancestors paint (and are culled) within their descendants' bounds.
                    self.grow_ancestor_bounds(id, bounds);
                }
            }
            if contained && self.pending_layout_events.len() > start {
                reports.push((id, start));
            }
        }
        if contained {
            self.settle_bounds_above(boundaries, &was);
        } else {
            self.grow_placed(placements);
        }
        if reports.len() > 1 {
            self.order_reports(&reports);
        }
        Ok(true)
    }

    /// After `boundaries` were placed (their bounds before: `was`), their ancestors' bounds as
    /// the whole layout's `positions` makes them: from what each one holds, up to one that
    /// clips (its own box bounds it). An ancestor of boundaries that only grew grows by them;
    /// one above a boundary that shrank takes its children's bounds again, the deepest first.
    fn settle_bounds_above(&mut self, boundaries: &[NodeKey], was: &[BoxRect]) {
        let mut shrunk: Vec<NodeKey> = Vec::new();
        for (&id, &before) in boundaries.iter().zip(was) {
            let bounds = self.entries[id].bounds;
            if bounds.union(before) != bounds {
                shrunk.push(id);
                continue;
            }
            let mut ancestor = self.entries[id].parent;
            while let Some(current) = ancestor {
                let entry = &mut self.entries[current];
                if clips_overflow(&entry.node) {
                    break;
                }
                entry.bounds = entry.bounds.union(bounds);
                ancestor = entry.parent;
            }
        }
        if shrunk.is_empty() {
            return;
        }
        let mut depths: HashMap<NodeKey, usize> = HashMap::default();
        for id in shrunk {
            let mut chain: Vec<NodeKey> = Vec::new();
            let mut ancestor = self.entries[id].parent;
            while let Some(current) = ancestor {
                let entry = &self.entries[current];
                if depths.contains_key(&current) || clips_overflow(&entry.node) {
                    break;
                }
                chain.push(current);
                ancestor = entry.parent;
            }
            let mut depth = 0;
            while let Some(current) = ancestor {
                depth += 1;
                ancestor = self.entries[current].parent;
            }
            for current in chain.into_iter().rev() {
                depths.insert(current, depth);
                depth += 1;
            }
        }
        let mut settling: Vec<(usize, NodeKey)> =
            depths.into_iter().map(|(id, depth)| (depth, id)).collect();
        settling.sort_unstable_by_key(|&(depth, _)| std::cmp::Reverse(depth));
        for (_, id) in settling {
            let entry = &self.entries[id];
            let (reach, _) = paint_reach(&entry.node, entry.rect);
            let bounds = entry
                .children
                .iter()
                .fold(entry.rect.inset(reach), |bounds, &child| {
                    bounds.union(self.entries[child].bounds)
                });
            self.entries[id].bounds = bounds;
        }
    }

    /// Places a subtree laid out on its own (`positions`) where its parent is.
    fn place_subtree(&mut self, id: NodeKey) -> Result<BoxRect, String> {
        let parent_origin = self.children_origin(self.entries[id].parent)?;
        self.positions(id, parent_origin)
    }

    /// `place_subtree` for one of `placements`, subtrees placed together that hold none of
    /// each other: placing one moves nothing above another, so each parent's origin is found
    /// once, and the bounds they add grow its ancestors once (`grow_placed`).
    fn place_in(&mut self, id: NodeKey, placements: &mut Placements) -> Result<(), String> {
        let parent = self.entries[id].parent;
        let origin = match placements.get(&parent) {
            Some(&(origin, _)) => origin,
            None => self.children_origin(parent)?,
        };
        let bounds = self.positions(id, origin)?;
        placements
            .entry(parent)
            .and_modify(|(_, grown)| *grown = grown.union(bounds))
            .or_insert((origin, bounds));
        Ok(())
    }

    /// Puts what placing boundaries reported (`reports`: each boundary and where its events
    /// start, in the order placed) in the document order of the boundaries, the order a whole
    /// layout placing every box reports it in.
    fn order_reports(&mut self, reports: &[(NodeKey, usize)]) {
        let from = reports[0].1;
        let end = self.pending_layout_events.len();
        let mut chunks: Vec<(NodeKey, Range<usize>)> = reports
            .iter()
            .enumerate()
            .map(|(at, &(id, start))| {
                let stop = reports.get(at + 1).map_or(end, |&(_, next)| next);
                (id, start - from..stop - from)
            })
            .collect();
        chunks.sort_by(|a, b| self.document_order(self.entries.id(a.0), self.entries.id(b.0)));
        let mut events: Vec<Option<Event>> =
            self.pending_layout_events.drain(from..).map(Some).collect();
        for (_, range) in chunks {
            self.pending_layout_events
                .extend(events[range].iter_mut().filter_map(Option::take));
        }
    }

    /// Widens the ancestors' bounds by what `placements` placed under them.
    fn grow_placed(&mut self, placements: Placements) {
        for (parent, (_, bounds)) in placements {
            self.grow_bounds_from(parent, bounds);
        }
    }

    /// Whether subtrees side by side are placed together (`place_in`): tests compare it with
    /// placing each alone.
    fn places_together(&self) -> bool {
        #[cfg(test)]
        return !self.placement_batches_off;
        #[cfg(not(test))]
        true
    }

    /// Whether none of `ids` lies inside another of them.
    fn disjoint(&self, ids: &[NodeKey]) -> bool {
        let given: HashSet<NodeKey> = ids.iter().copied().collect();
        // Ancestors walked already: none of them, nor any above them, is one of `ids`.
        let mut outside: HashSet<NodeKey> = HashSet::default();
        for &id in ids {
            let mut ancestor = self.entries.get(id).and_then(|entry| entry.parent);
            while let Some(current) = ancestor {
                if given.contains(&current) {
                    return false;
                }
                if !outside.insert(current) {
                    break;
                }
                ancestor = self.entries.get(current).and_then(|entry| entry.parent);
            }
        }
        true
    }

    /// Widens the bounds of `id`'s ancestors that do not clip by `bounds`.
    fn grow_ancestor_bounds(&mut self, id: NodeKey, bounds: BoxRect) {
        self.grow_bounds_from(self.entries[id].parent, bounds);
    }

    /// Widens the bounds of `ancestor` and those above it that do not clip by `bounds`.
    fn grow_bounds_from(&mut self, mut ancestor: Option<NodeKey>, bounds: BoxRect) {
        // Wider than `positions` makes them where a subtree shrank or lies in one that clips.
        self.positions_stale = true;
        while let Some(current) = ancestor {
            let entry = &mut self.entries[current];
            if !clips_overflow(&entry.node) {
                entry.bounds = entry.bounds.union(bounds);
            }
            ancestor = entry.parent;
        }
    }

    /// Defers the texts that changed inside offscreen layout boundaries (see `layout_boundary`),
    /// where nothing else changed: such a boundary keeps its size, so nothing outside it moves,
    /// and none of it shows. `finish_deferred_layout` shapes and lays them out once the frame
    /// with what shows is presented: a list whose every row changed paints its visible rows first.
    pub(super) fn defer_offscreen_texts(&mut self, width: f32, height: f32) {
        *self.width_independent_memo.borrow_mut() = Some(HashMap::default());
        self.defer_offscreen_texts_memoized(width, height);
        *self.width_independent_memo.borrow_mut() = None;
    }

    pub(super) fn defer_offscreen_texts_memoized(&mut self, width: f32, height: f32) {
        self.deferred_boundaries.clear();
        self.deferred_texts.clear();
        let (x0, y0) = (f64::from(self.viewport.0), f64::from(self.viewport.1));
        let window = self.near_with_overlays(BoxRect::new(
            x0,
            y0,
            x0 + f64::from(width),
            y0 + f64::from(height),
        ));
        // Boundary → whether it qualifies; the texts each one would defer.
        let mut verdicts: HashMap<NodeKey, bool> = HashMap::default();
        let mut texts: Vec<(NodeKey, NodeKey)> = Vec::new();
        if !self.index.virtual_lists.is_empty() || !self.index.report_sizes.is_empty() {
            return;
        }
        for &id in &self.dirty_entries {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            if !(entry.layout_dirty
                || entry.structure_dirty
                || entry.measure_dirty
                || entry.layout_id.is_none())
            {
                continue;
            }
            let mut ancestor = entry.parent;
            let boundary = loop {
                let Some(candidate) = ancestor else {
                    // The whole tree lays out: nothing to defer.
                    return;
                };
                if self.layout_boundary(candidate) {
                    break candidate;
                }
                ancestor = self.entries[candidate].parent;
            };
            let plain_text = entry.measure_dirty
                && !entry.layout_dirty
                && !entry.structure_dirty
                && entry.layout_id.is_some()
                && matches!(entry.node.kind, NodeKind::Text | NodeKind::Button);
            if !plain_text {
                verdicts.insert(boundary, false);
                continue;
            }
            verdicts.entry(boundary).or_insert(true);
            texts.push((id, boundary));
        }
        // A list's rows share their parent's scroll offset: found once.
        let mut offsets: HashMap<NodeKey, Vec2> = HashMap::default();
        let focused = self.focused.as_deref().and_then(|id| self.entries.key(id));
        let mut stack = Vec::new();
        for (&boundary, verdict) in verdicts.iter_mut() {
            if *verdict {
                *verdict =
                    self.offscreen_and_plain(boundary, window, &mut offsets, focused, &mut stack);
            }
        }
        for (text, boundary) in texts {
            if verdicts[&boundary] {
                self.deferred_texts.insert(text);
            }
        }
        self.deferred_boundaries = verdicts
            .into_iter()
            .filter_map(|(boundary, verdict)| verdict.then_some(boundary))
            .collect();
    }

    /// Nothing of the boundary shows in the window, and it holds nothing placed outside the
    /// tree's own painting (a video, a native surface, a text field's caret and IME box).
    /// `focused`: the focused node's handle; `stack`: room for the walk, kept between calls.
    pub(super) fn offscreen_and_plain(
        &self,
        boundary: NodeKey,
        window: BoxRect,
        offsets: &mut HashMap<NodeKey, Vec2>,
        focused: Option<NodeKey>,
        stack: &mut Vec<NodeKey>,
    ) -> bool {
        let Some(entry) = self.entries.get(boundary) else {
            return false;
        };
        // Neither it nor its parent scrolls or is a portal: it shows where its parent's
        // offset puts it (`ancestor_scroll_offset`), which its siblings share.
        let offset = match entry.parent {
            Some(parent)
                if !entry.node.portal
                    && entry.flags.bits & NodeFlags::STICKY == 0
                    && entry.scroll == 0.0
                    && entry.scroll_x == 0.0
                    && self.entries[parent].scroll == 0.0
                    && self.entries[parent].scroll_x == 0.0 =>
            {
                *offsets
                    .entry(parent)
                    .or_insert_with(|| self.ancestor_scroll_offset(parent))
            }
            _ => self.ancestor_scroll_offset(boundary),
        };
        let rect = entry.rect - offset;
        if rect.x1 > window.x0 && rect.x0 < window.x1 && rect.y1 > window.y0 && rect.y0 < window.y1
        {
            return false;
        }
        // A list row is a handful of nodes; a large subtree is not worth walking.
        stack.clear();
        stack.push(boundary);
        let mut walked = 0;
        while let Some(id) = stack.pop() {
            walked += 1;
            let Some(entry) = self.entries.get(id) else {
                return false;
            };
            if walked > 64
                || matches!(
                    entry.node.kind,
                    NodeKind::Video
                        | NodeKind::Surface
                        | NodeKind::Scene
                        | NodeKind::Input
                        | NodeKind::Textarea
                )
                || focused == Some(id)
            {
                return false;
            }
            stack.extend(&entry.children);
        }
        true
    }

    /// Shapes the deferred texts now and gives back their boundaries, deferring nothing.
    pub(super) fn prepare_deferred_texts(&mut self) -> Vec<NodeKey> {
        let texts = std::mem::take(&mut self.deferred_texts);
        let (text, entries) = (&mut self.text, &self.entries);
        text.prepare_dirty(
            texts
                .iter()
                .filter_map(|&id| entries.get(id))
                .filter(|entry| entry.measure_dirty)
                .map(|entry| &*entry.node),
        );
        std::mem::take(&mut self.deferred_boundaries)
    }

    /// Shapes a text again if its layout was dropped offscreen (`TextEngine::evict`), or for the
    /// first time if it was left unshaped (`prepare_dirty_texts`).
    pub(crate) fn ensure_text(&mut self, id: impl EntryKey) {
        if !(self.text.evicted.is_empty() && self.text.unshaped.is_empty())
            && let Some(entry) = self.entries.get(id)
            && (self.text.evicted.contains_key(&entry.node.key)
                || self.text.unshaped.contains(&entry.node.key))
        {
            let node = entry.node.clone();
            self.text.prepare(&node);
        }
    }

    /// Drops the layouts of plain texts far outside the window (more than a window's height
    /// away), keeping their sizes: a long list keeps a few rows' worth of shaped text instead
    /// of all of it (~4.7 KB per label). They are shaped again before they paint, or when a
    /// layout asks for a width they were never measured at. Runs only when texts were shaped
    /// since the last time.
    pub(crate) fn evict_offscreen_texts(&mut self) -> bool {
        if self.text.shapes == self.shapes_at_eviction || self.static_selection.is_some() {
            return false;
        }
        self.shapes_at_eviction = self.text.shapes;
        let Some((width, height)) = self.laid_out_size else {
            return false;
        };
        let (x0, y0) = (f64::from(self.viewport.0), f64::from(self.viewport.1));
        let (w, h) = (f64::from(width), f64::from(height));
        let near =
            self.near_with_overlays(BoxRect::new(x0 - w, y0 - h, x0 + 2.0 * w, y0 + 2.0 * h));
        let mut offsets: HashMap<NodeKey, Vec2> = HashMap::default();
        let mut far: Vec<NodeKey> = Vec::new();
        let focused = self.focused.as_deref().and_then(|id| self.entries.key(id));
        // The shaped texts only: after the first eviction a few screens' worth, not the tree.
        for &id in self.text.layouts.keys() {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            let node = &entry.node;
            // A text holding controls (`TextEngine::measure_inline`) is not: shaped again, its
            // boxes would have no size until the next layout.
            if !matches!(node.kind, NodeKind::Text | NodeKind::Button)
                || !entry.children.is_empty()
                || node.rich.is_some()
                || node.extra().runs.is_some()
                || node.extra().highlight.is_some()
                || entry.measure_dirty
                || focused == Some(id)
                || self.text.truncated.contains_key(&id)
                || self.text.clamps.contains_key(&id)
            {
                continue;
            }
            let offset = match entry.parent {
                Some(parent) => *offsets
                    .entry(parent)
                    .or_insert_with(|| self.ancestor_scroll_offset(parent)),
                None => Vec2::ZERO,
            };
            let rect = entry.rect - offset;
            if rect.x1 < near.x0 || rect.x0 > near.x1 || rect.y1 < near.y0 || rect.y0 > near.y1 {
                far.push(id);
            }
        }
        let mut evicted = false;
        for id in far {
            evicted |= self.text.evict(id);
        }
        evicted
    }

    /// Frees the layouts of texts set in place since the last frame and every entry removed
    /// until now, at once.
    #[cfg(test)]
    pub(crate) fn release_retired_text(&mut self) {
        self.retire_frame();
        self.release_retired_entries();
        self.text.prune_shared_sizes();
    }

    /// Removed entries not freed yet: since the last frame and waiting for the slices.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        self.retired_entries.len() + self.releasing.len()
    }

    /// After a frame, or when none comes: frees the layouts of texts set in place since the
    /// last one (`TextEngine::retired`), and leaves the entries removed since to the slices
    /// (`release_retired_slice`).
    pub(crate) fn retire_frame(&mut self) {
        self.sliced = true;
        self.text.retired = Vec::new();
        self.text.retired_rich = Vec::new();
        let retired = std::mem::take(&mut self.retired_entries);
        if self.releasing.is_empty() {
            self.releasing = retired;
        } else {
            self.releasing.extend(retired);
        }
    }

    /// Whether removed entries a frame has gone past wait to be freed.
    pub(crate) fn releasing_retired(&self) -> bool {
        !self.releasing.is_empty()
    }

    /// Frees removed entries a frame has gone past (`retire_frame`), with their text engine
    /// state and layout nodes, for about `budget`: the clock is read every few entries, so a
    /// small removal goes in one go. Over the bound (`retired_max`), at least as many as were
    /// made since the last slice: the tree and what waits then stay within the largest tree
    /// plus the bound, for a share of the work that made them (freeing an entry takes a
    /// fraction of making it). Whether any are left.
    pub(crate) fn release_retired_slice(&mut self, budget: std::time::Duration) -> bool {
        let made = std::mem::take(&mut self.made);
        let owed = made.min(self.releasing.len().saturating_sub(self.retired_max));
        let started = std::time::Instant::now();
        let mut freed = 0_usize;
        while let Some(entry) = self.releasing.pop() {
            self.free_retired(&entry);
            freed += 1;
            if freed >= owed
                && freed.is_multiple_of(16)
                && !self.releasing.is_empty()
                && started.elapsed() >= budget
            {
                return true;
            }
        }
        // All of them: their tables go as well, and the shared sizes no layout holds.
        self.releasing = Vec::new();
        if self.retired_entries.is_empty() {
            self.text_forget = HashMap::default();
        }
        self.text.prune_shared_sizes();
        false
    }

    /// Frees every removed entry at once: those since the last frame, and any waiting for the
    /// slices.
    pub(crate) fn release_retired_entries(&mut self) {
        for entry in std::mem::take(&mut self.releasing) {
            self.free_retired(&entry);
        }
        for entry in std::mem::take(&mut self.retired_entries) {
            self.free_retired(&entry);
        }
        self.text_forget = HashMap::default();
    }

    /// Lets go of what the text engine and the layout keep for a removed entry.
    fn free_retired(&mut self, entry: &Entry) {
        if !self.text_forget.is_empty()
            && let Some(kind) = self.text_forget.remove(&entry.node.key)
        {
            self.text.forget(entry.node.key, kind);
        }
        if let Some(layout_id) = entry.layout_id {
            self.layout
                .remove(layout_id)
                .expect("retained layout node exists");
        }
    }

    /// Lays out what the last layout left offscreen (`defer_offscreen_texts`), for the frame
    /// after the one that left it: the window loop calls it once that frame is presented, and
    /// every `compute` before laying out anything else.
    pub(crate) fn finish_deferred_layout(&mut self) -> Result<bool, String> {
        if self.deferred_boundaries.is_empty() {
            return Ok(false);
        }
        let boundaries = self.prepare_deferred_texts();
        self.mark_dirty_paths();
        let disjoint = boundaries.len() > 1 && self.disjoint(&boundaries);
        if !self.lay_out_boundaries(&boundaries, disjoint, false)? {
            // A text that measured unlike its box after all: the next layout is a whole one.
            self.dirty.full = true;
            self.dirty.layout = true;
        }
        self.prune_dirty_entries();
        self.dirty.paint = true;
        Ok(true)
    }

    /// Whether a whole layout may leave `id`'s insides as they were (`defer_offscreen_subtrees`)
    /// and still come out exactly as laying them out would. Its parent, a flex container, sizes
    /// it as the same algorithm measures it (`TaffyTree::set_deferred`), from the layout tree
    /// as it is now (`build_layout` brings every change there first), and its insides are laid
    /// out at that size before they show; a change inside it lays the whole tree out again
    /// (`compute_within_boundaries`). Its box then comes out the same, and what its insides
    /// would add must not reach past it: what overflows it stops at a box that clips without
    /// scrolling (no scroll extent reads it), and no baseline lines it up. It must also be small
    /// (one step of the idle work) and hold nothing that reads its own box or moves.
    fn deferrable(&self, id: NodeKey, parent: NodeKey, clipped_above: bool) -> bool {
        use taffy::style::Overflow;
        let (Some(entry), Some(parent_entry)) = (self.entries.get(id), self.entries.get(parent))
        else {
            return false;
        };
        let (Some(layout_id), Some(parent_layout)) = (entry.layout_id, parent_entry.layout_id)
        else {
            return false;
        };
        let (Ok(style), Ok(parent_style)) = (
            self.layout.style(layout_id),
            self.layout.style(parent_layout),
        ) else {
            return false;
        };
        let baseline = |align: Option<taffy::AlignItems>| {
            align.is_some_and(|align| align.keyword == taffy::AlignItemsKeyword::Baseline)
        };
        if entry.children.is_empty()
            || entry.structure_dirty
            || entry.layout_dirty
            || parent_entry.layout_dirty
            || parent_entry.structure_dirty
            || entry.animates()
            || self.layout_pinned.contains(&entry.node.id)
            || parent_style.display != Display::Flex
            || baseline(parent_style.align_items)
            || baseline(style.align_self)
            || style.position != taffy::style::Position::Relative
            // A sticky box shows away from where it is laid out: it may show though far.
            || entry.flags.bits & NodeFlags::STICKY != 0
        {
            return false;
        }
        let clips = |overflow: Overflow| overflow != Overflow::Visible;
        if !(clipped_above || (clips(style.overflow.x) && clips(style.overflow.y))) {
            return false;
        }
        // Counted in the layout tree (no lookup by id).
        let mut stack = vec![layout_id];
        let mut nodes = 0;
        while let Some(current) = stack.pop() {
            nodes += 1;
            if nodes > MAX_DEFERRED_NODES {
                return false;
            }
            for index in 0..self.layout.child_count(current) {
                if let Ok(child) = self.layout.child_at_index(current, index) {
                    stack.push(child);
                }
            }
        }
        true
    }

    /// Whether `id` or an ancestor is lined up by baseline: a baseline comes from a first child,
    /// which may lie in a subtree left out (`deferrable` checks the subtree's own alignment).
    fn baseline_above(&self, id: NodeKey) -> bool {
        let baseline = |align: Option<taffy::AlignItems>| {
            align.is_some_and(|align| align.keyword == taffy::AlignItemsKeyword::Baseline)
        };
        let style_of = |node: NodeKey| {
            self.entries
                .get(node)
                .and_then(|entry| entry.layout_id)
                .and_then(|layout_id| self.layout.style(layout_id).ok())
        };
        let mut current = Some(id);
        while let Some(node) = current {
            let Some(style) = style_of(node) else {
                return true;
            };
            if baseline(style.align_self) {
                return true;
            }
            current = self.entries.get(node).and_then(|entry| entry.parent);
            if let Some(parent) = current
                && style_of(parent).is_none_or(|style| baseline(style.align_items))
            {
                return true;
            }
        }
        false
    }

    /// Whether `id` or an ancestor holds a search highlight: its matches and their order come
    /// from where every text inside lies (`resolve_highlights`).
    fn highlighted_within(&self, id: NodeKey) -> bool {
        if self.index.highlights.is_empty() {
            return false;
        }
        let mut current = Some(id);
        while let Some(node) = current {
            let Some(entry) = self.entries.get(node) else {
                return false;
            };
            if entry.node.extra().highlight.is_some() {
                return true;
            }
            current = entry.parent;
        }
        false
    }

    /// The nodes holding a search highlight and their ancestors: a subtree among them holds
    /// one inside, whose matches come from where its texts lie.
    fn highlight_paths(&self) -> HashSet<NodeKey> {
        let mut paths: HashSet<NodeKey> = HashSet::default();
        for id in &self.index.highlights {
            let mut current = self.entries.key(id);
            while let Some(node) = current {
                if !paths.insert(node) {
                    break;
                }
                current = self.entries.get(node).and_then(|entry| entry.parent);
            }
        }
        paths
    }

    /// Lays out the subtrees left out inside a search highlight, or holding one, before the
    /// highlight reads the boxes of the texts there.
    pub(super) fn finish_highlighted_subtrees(&mut self) -> Result<(), String> {
        if self.deferred_subtrees.is_empty() || self.index.highlights.is_empty() {
            return Ok(());
        }
        let paths = self.highlight_paths();
        let due: Vec<NodeKey> = self
            .deferred_subtrees
            .iter()
            .copied()
            .filter(|&id| paths.contains(&id) || self.highlighted_within(id))
            .collect();
        for id in due {
            if !self.finish_deferred_subtree(id)? {
                self.undefer_subtrees();
                return Ok(());
            }
        }
        Ok(())
    }

    /// Whether what `id`'s children overflow stops at a box clipping it (in both axes) that is
    /// no scroll area: `id` itself, or an ancestor. A scroll area on the way (one scrolling a
    /// single axis clips neither for this) reads it into its extent.
    fn overflow_contained(&self, id: NodeKey) -> bool {
        use taffy::style::Overflow;
        let mut current = Some(id);
        while let Some(node) = current {
            let Some(entry) = self.entries.get(node) else {
                return false;
            };
            let Some(style) = entry
                .layout_id
                .and_then(|layout_id| self.layout.style(layout_id).ok())
            else {
                return false;
            };
            if matches!(
                entry.node.kind,
                NodeKind::Scroll | NodeKind::Textarea | NodeKind::Code
            ) {
                return false;
            }
            if style.overflow.x != Overflow::Visible && style.overflow.y != Overflow::Visible {
                return true;
            }
            current = entry.parent;
        }
        false
    }

    /// Before a whole layout in the window's frame loop: the subtrees lying more than a window
    /// away from it (where the last layout put them) are sized and placed but not laid out
    /// inside (`TaffyTree::set_deferred`), as a browser skips `content-visibility: auto` boxes.
    /// A window resize then lays out what shows, not a long list's every row. Only subtrees
    /// whose layout cannot change anything outside them qualify (`deferrable`), and a deferral
    /// lasts at most `MAX_DEFERRAL` across the layouts of a resize (`resized`) before a whole
    /// one lays everything out. Other layouts (a keystroke's update) leave that to the idle
    /// work. False, deferring nothing, when that bound is reached.
    pub(super) fn defer_offscreen_subtrees(
        &mut self,
        width: f32,
        height: f32,
        resized: bool,
    ) -> bool {
        if resized
            && self
                .deferring_since
                .is_some_and(|since| since.elapsed() >= MAX_DEFERRAL)
        {
            self.deferring_since = None;
            return false;
        }
        let (x0, y0) = (f64::from(self.viewport.0), f64::from(self.viewport.1));
        let (w, h) = (f64::from(width), f64::from(height));
        let near =
            self.near_with_overlays(BoxRect::new(x0 - w, y0 - h, x0 + 2.0 * w, y0 + 2.0 * h));
        let focus_chain = self.focus_chain();
        let highlight_paths = self.highlight_paths();
        let mut deferred = Vec::new();
        let mut stack: Vec<(NodeKey, Vec2)> = vec![(self.root_key(), Vec2::ZERO)];
        while let Some((id, offset)) = stack.pop() {
            let entry = &self.entries[id];
            let offset = offset + Vec2::new(entry.scroll_x, entry.scroll);
            // Asked once for a list's rows.
            let mut contained = None;
            let mut aligned = None;
            for &child in &entry.children {
                let inside = &self.entries[child];
                let shown = inside.bounds - offset;
                let far = shown.x1 < near.x0
                    || shown.x0 > near.x1
                    || shown.y1 < near.y0
                    || shown.y0 > near.y1;
                if far
                    && !focus_chain.contains(&child)
                    && !highlight_paths.contains(&child)
                    && !*aligned.get_or_insert_with(|| {
                        self.baseline_above(id) || self.highlighted_within(id)
                    })
                    && self.deferrable(
                        child,
                        id,
                        *contained.get_or_insert_with(|| self.overflow_contained(id)),
                    )
                {
                    deferred.push(child);
                } else {
                    stack.push((child, offset - self.sticky_shift(child)));
                }
            }
        }
        self.deferred_subtrees = deferred;
        self.mark_deferred(0);
        if resized && !self.deferred_subtrees.is_empty() {
            self.deferring_since
                .get_or_insert_with(std::time::Instant::now);
        } else {
            self.deferring_since = None;
        }
        true
    }

    /// The focused node and its ancestors: never left out.
    fn focus_chain(&self) -> HashSet<NodeKey> {
        let mut chain: HashSet<NodeKey> = HashSet::default();
        let mut current = self.focused.as_deref().and_then(|id| self.entries.key(id));
        while let Some(id) = current {
            chain.insert(id);
            current = self.entries.get(id).and_then(|entry| entry.parent);
        }
        chain
    }

    /// Marks `deferred_subtrees` from `from` on as left out, and notes when.
    fn mark_deferred(&mut self, from: usize) {
        for &id in &self.deferred_subtrees[from..] {
            let entry = &mut self.entries[id];
            entry.layout_deferred = true;
            self.layout.set_deferred(entry.layout_id.unwrap(), true);
        }
        if !self.deferred_subtrees.is_empty() {
            self.deferred_subtrees_at = Some(std::time::Instant::now());
        }
    }

    /// After a whole layout built them, and before it lays out: the subtrees new to the tree
    /// (`created`, each under a node laid out before), and those the last layout left out that
    /// `defer_offscreen_subtrees` could not judge (their parent changed), are left out as it
    /// leaves far ones, under the same conditions (`deferrable`), as a browser skips
    /// `content-visibility: auto` boxes. Where they land is known once the layout placed them:
    /// those near the window lay out right after it (`finish_near_deferred_subtrees`), before
    /// anything paints; the rest when the idle work, a scroll or a reader reaches them. A list
    /// of rows of fixed size mounted at once lays out a window's worth of rows. Only subtrees
    /// their parent sizes from style alone (`sized_alone`) wait: one sized by its content would
    /// be measured again by every whole layout until laid out.
    pub(super) fn defer_new_subtrees(&mut self, created: Vec<NodeKey>) {
        let from = self.deferred_subtrees.len();
        let focus_chain = self.focus_chain();
        let highlight_paths = self.highlight_paths();
        // Per parent whether a baseline or a search highlight is read above and overflow stops
        // at a clip: a list's rows share one.
        let mut asked: Option<(NodeKey, bool, bool)> = None;
        let mut stack = created;
        while let Some(id) = stack.pop() {
            let Some(entry) = self.entries.get(id).filter(|entry| !entry.layout_deferred) else {
                continue;
            };
            let deferred = entry.parent.is_some_and(|parent| {
                let (aligned, contained) = match asked {
                    Some((of, aligned, contained)) if of == parent => (aligned, contained),
                    _ => {
                        let answer = (
                            self.baseline_above(parent) || self.highlighted_within(parent),
                            self.overflow_contained(parent),
                        );
                        asked = Some((parent, answer.0, answer.1));
                        answer
                    }
                };
                !aligned
                    && !focus_chain.contains(&id)
                    && !highlight_paths.contains(&id)
                    && self.deferrable(id, parent, contained)
                    && self.sized_alone(id)
            });
            if deferred {
                self.deferred_subtrees.push(id);
            } else {
                stack.extend(&self.entries[id].children);
            }
        }
        self.mark_deferred(from);
    }

    /// Clears the marks `defer_offscreen_subtrees` left, laying out nothing: the layout that
    /// follows lays those subtrees out (their cached layouts, and their ancestors', go).
    pub(super) fn undefer_subtrees(&mut self) {
        for id in std::mem::take(&mut self.deferred_subtrees) {
            if let Some(entry) = self.entries.get_mut(id) {
                entry.layout_deferred = false;
                if let Some(layout_id) = entry.layout_id {
                    self.layout.set_deferred(layout_id, false);
                    let _ = self.layout.mark_dirty(layout_id);
                }
            }
        }
        self.deferred_subtrees_at = None;
    }

    /// Lays out the deferred subtree holding `id`, if one does: its box is read now (to reveal
    /// it, for assistive technology).
    pub(crate) fn finish_deferred_holding(&mut self, id: impl EntryKey) -> Result<(), String> {
        if self.deferred_subtrees.is_empty() {
            return Ok(());
        }
        let mut current = id.key_in(&self.entries);
        while let Some(node) = current {
            let Some(entry) = self.entries.get(node) else {
                return Ok(());
            };
            if entry.layout_deferred {
                self.finish_deferred_subtree(node)?;
                return Ok(());
            }
            current = entry.parent;
        }
        Ok(())
    }

    /// Lays out the deferred subtrees that now lie within a window of the window (a layout or
    /// a scroll brought them there). False when one came out at another size: the whole tree
    /// lays out then.
    pub(crate) fn finish_near_deferred_subtrees(
        &mut self,
        width: f32,
        height: f32,
    ) -> Result<bool, String> {
        if self.deferred_subtrees.is_empty() {
            return Ok(true);
        }
        let (x0, y0) = (f64::from(self.viewport.0), f64::from(self.viewport.1));
        let (w, h) = (f64::from(width), f64::from(height));
        let near =
            self.near_with_overlays(BoxRect::new(x0 - w, y0 - h, x0 + 2.0 * w, y0 + 2.0 * h));
        let mut offsets: HashMap<NodeKey, Vec2> = HashMap::default();
        let mut due = Vec::new();
        for &id in &self.deferred_subtrees {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            let offset = match entry.parent {
                Some(parent) => *offsets.entry(parent).or_insert_with(|| {
                    self.ancestor_scroll_offset(parent) + {
                        let parent = &self.entries[parent];
                        Vec2::new(parent.scroll_x, parent.scroll)
                    }
                }),
                None => Vec2::ZERO,
            };
            let shown = entry.bounds - offset;
            if shown.x1 >= near.x0
                && shown.x0 <= near.x1
                && shown.y1 >= near.y0
                && shown.y0 <= near.y1
            {
                due.push(id);
            }
        }
        self.shape_unshaped_in(&due);
        if due.len() < 2 || !self.places_together() || !self.disjoint(&due) {
            for id in due {
                if !self.finish_deferred_subtree(id)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        // Side by side (a list's rows): the changes are marked once, and they are placed
        // together (`place_in`).
        let mut placements = Placements::default();
        let mut marked = false;
        let mut taken = 0;
        let mut outcome = Ok(true);
        for &id in &due {
            taken += 1;
            let Some(layout_id) = self.undefer_one(id) else {
                continue;
            };
            if !std::mem::replace(&mut marked, true) {
                self.mark_dirty_paths();
            }
            match self.lay_out_undeferred(id, layout_id, Some(&mut placements)) {
                Ok(true) => {}
                other => {
                    outcome = other;
                    break;
                }
            }
        }
        self.grow_placed(placements);
        // Each one taken goes from the list as `finish_deferred_subtree` takes it, the last
        // moved into its place: the idle work goes on from the end in the same order.
        for &id in &due[..taken] {
            if let Some(at) = self
                .deferred_subtrees
                .iter()
                .rposition(|&deferred| deferred == id)
            {
                self.deferred_subtrees.swap_remove(at);
            }
        }
        outcome
    }

    /// Lays out deferred subtrees for up to `budget`, the window's idle work after a resize.
    /// True when some are left.
    pub(crate) fn finish_deferred_subtrees(
        &mut self,
        budget: std::time::Duration,
    ) -> Result<bool, String> {
        if self.deferred_subtrees.is_empty() {
            return Ok(false);
        }
        if budget == std::time::Duration::MAX {
            self.shape_unshaped(true);
        }
        let started = std::time::Instant::now();
        while let Some(&id) = self.deferred_subtrees.last() {
            if started.elapsed() >= budget {
                return Ok(true);
            }
            if !self.finish_deferred_subtree(id)? {
                // Another size after all: the next layout is a whole one.
                self.undefer_subtrees();
                self.dirty.full = true;
                self.dirty.layout = true;
                return Ok(false);
            }
        }
        self.deferred_subtrees_at = None;
        self.deferring_since = None;
        // Their boxes are final now: report the sizes the layout left out.
        self.report_sizes();
        Ok(false)
    }

    /// Lays out the subtree of a deferred node inside the box its parent gave it, as
    /// `lay_out_boundaries` does. False when it came out at another size.
    fn finish_deferred_subtree(&mut self, id: NodeKey) -> Result<bool, String> {
        if let Some(at) = self
            .deferred_subtrees
            .iter()
            .rposition(|&deferred| deferred == id)
        {
            self.deferred_subtrees.swap_remove(at);
        }
        let Some(layout_id) = self.undefer_one(id) else {
            return Ok(true);
        };
        // What changed inside it while it waited reaches the layout tree first.
        self.mark_dirty_paths();
        self.lay_out_undeferred(id, layout_id, None)
    }

    /// Lets `id` be laid out inside again, if it was left out: its layout node then.
    fn undefer_one(&mut self, id: NodeKey) -> Option<NodeId> {
        let entry = self.entries.get_mut(id)?;
        let layout_id = entry.layout_id.filter(|_| entry.layout_deferred)?;
        entry.layout_deferred = false;
        self.layout.set_deferred(layout_id, false);
        Some(layout_id)
    }

    /// Lays out the subtree `undefer_one` let go of, its changes marked, inside its box, and
    /// places it (with `placements`, see `place_in`). False when it came out at another size.
    fn lay_out_undeferred(
        &mut self,
        id: NodeKey,
        layout_id: NodeId,
        placements: Option<&mut Placements>,
    ) -> Result<bool, String> {
        self.build_layout(id, None)?;
        let text = &mut self.text;
        let nodes = &self.entries;
        let images = &self.images;
        let videos = &self.video_frames;
        let measure_calls = &mut self.measure_calls;
        let same_size = self
            .layout
            .compute_subtree_layout_with_measure(
                layout_id,
                leaf_measure(text, nodes, images, videos, measure_calls),
            )
            .map_err(|e| e.to_string())?;
        if !same_size {
            self.dirty.full = true;
            self.dirty.layout = true;
            return Ok(false);
        }
        self.mark_paint_changed(id);
        // Search highlights read the texts' boxes.
        self.highlight_dirty = true;
        match placements {
            Some(placements) => self.place_in(id, placements)?,
            None => {
                let bounds = self.place_subtree(id)?;
                self.grow_ancestor_bounds(id, bounds);
            }
        }
        Ok(true)
    }
}
