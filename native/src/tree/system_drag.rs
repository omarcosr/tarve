//! Drags from other apps over the window (`dataDrag*` and the file drop events, and the effect
//! the system shows for them), the drag image of an element dragged out to other apps, and the
//! auto-scroll every drag gets near a scroll area's edge.
use super::*;
pub use crate::protocol::DropEffect;

impl DropEffect {
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Copy => "copy",
            Self::Move => "move",
            Self::Link => "link",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "none" => Self::None,
            "copy" => Self::Copy,
            "move" => Self::Move,
            "link" => Self::Link,
            _ => return None,
        })
    }

    /// Its bit in a set of effects (`DropEffects`); none has none.
    pub const fn bit(self) -> DropEffects {
        match self {
            Self::None => 0,
            Self::Copy => 1,
            Self::Move => 2,
            Self::Link => 4,
        }
    }

    /// The first of copy, move and link in `effects`.
    pub fn first_of(effects: DropEffects) -> Self {
        [Self::Copy, Self::Move, Self::Link]
            .into_iter()
            .find(|effect| effects & effect.bit() != 0)
            .unwrap_or(Self::None)
    }
}

/// A set of `DropEffect::bit`s: what a drag source allows.
pub type DropEffects = u8;
pub const ALL_EFFECTS: DropEffects = 7;

/// The effects named in `names` (`copy`, `move`, `link`); every one when the list is empty.
pub fn effects_named(names: &[String]) -> DropEffects {
    if names.is_empty() {
        return ALL_EFFECTS;
    }
    names
        .iter()
        .filter_map(|name| DropEffect::parse(name))
        .fold(0, |set, effect| set | effect.bit())
}

fn effect_names(effects: DropEffects) -> Vec<&'static str> {
    [DropEffect::Copy, DropEffect::Move, DropEffect::Link]
        .into_iter()
        .filter(|effect| effects & effect.bit() != 0)
        .map(DropEffect::name)
        .collect()
}

/// What a drag from another app carries, before it is dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DragKinds {
    pub text: bool,
    pub urls: bool,
    pub files: bool,
    pub image: bool,
}

impl DragKinds {
    pub fn of(data: &crate::protocol::DragData) -> Self {
        Self {
            text: data.text.is_some(),
            urls: !data.urls.is_empty(),
            files: !data.paths.is_empty(),
            image: data.image.is_some(),
        }
    }

    fn names(self) -> Vec<&'static str> {
        [
            (self.text, "text"),
            (self.urls, "urls"),
            (self.files, "files"),
            (self.image, "image"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }
}

/// A drag from another app (or out of this one) over the window.
pub(crate) struct SystemDrag {
    point: (f64, f64),
    kinds: DragKinds,
    effects: DropEffects,
    /// The dragged files, for `fileDragEnter`.
    paths: Vec<String>,
    /// The data drop target under the pointer, as last reported.
    over: Option<String>,
    /// The file drop target under the pointer, as last reported.
    file_over: Option<String>,
}

/// Logical px from a scroll area's edge within which a drag scrolls it (Chrome's autoscroll
/// belt), at most a quarter of the area's size.
const AUTO_SCROLL_BELT: f64 = 20.0;
/// px/s at the belt's inner border, at the edge, and the most past the edge (a text selection
/// dragged out of the area).
const AUTO_SCROLL_MIN_SPEED: f64 = 40.0;
const AUTO_SCROLL_EDGE_SPEED: f64 = 800.0;
const AUTO_SCROLL_MAX_SPEED: f64 = 4000.0;
/// The most time one frame catches up on after a late wake.
const AUTO_SCROLL_CATCH_UP_MS: f64 = 250.0;

/// How fast a drag at `point` scrolls an area showing `rect` along one axis: negative toward
/// the start, positive toward the end, 0 outside the belts or where it cannot scroll further.
/// `outside`: the point may be past the edge (a text selection), which scrolls faster still.
fn edge_speed(start: f64, end: f64, point: f64, offset: f64, max: f64, outside: bool) -> f64 {
    if max <= 0.0 {
        return 0.0;
    }
    let belt = AUTO_SCROLL_BELT.min((end - start) / 4.0);
    if belt <= 0.0 {
        return 0.0;
    }
    let speed = |distance: f64| {
        let depth = (belt - distance) / belt;
        (AUTO_SCROLL_EDGE_SPEED * depth * depth).clamp(AUTO_SCROLL_MIN_SPEED, AUTO_SCROLL_MAX_SPEED)
    };
    let (from_start, from_end) = (point - start, end - point);
    if !outside && (from_start < 0.0 || from_end < 0.0) {
        return 0.0;
    }
    if from_start < belt && from_start <= from_end && offset > 0.0 {
        -speed(from_start)
    } else if from_end < belt && offset < max {
        speed(from_end)
    } else {
        0.0
    }
}

impl Tree {
    /// Whether `id` takes drops of what `accepts` says: such a node, enabled and shown.
    fn drop_zone_enabled(&self, id: &str, accepts: impl Fn(&Node) -> bool) -> bool {
        if !self
            .entries
            .get(id)
            .is_some_and(|entry| accepts(&entry.node))
        {
            return false;
        }
        let mut current = Some(id);
        while let Some(current_id) = current {
            let Some(entry) = self.entries.get(current_id) else {
                return false;
            };
            if entry.node.disabled
                || entry.node.inert
                || entry.node.string("display", "flex") == "none"
            {
                return false;
            }
            current = self.entries.parent_of(entry);
        }
        true
    }

    /// The file drop target at a point (logical px), as for pointer drops.
    pub(crate) fn file_drop_target_at(&self, point: (f64, f64)) -> Option<String> {
        self.drop_target_at(point, None, |id| {
            self.drop_zone_enabled(id, |node| node.file_drop_target)
        })
    }

    /// The data drop target at a point (logical px), as for pointer drops.
    pub(crate) fn data_drop_target_at(&self, point: (f64, f64)) -> Option<String> {
        if self.index.data_drop_targets.is_empty() {
            return None;
        }
        self.drop_target_at(point, None, |id| {
            self.drop_zone_enabled(id, |node| node.extra().data_drop_target)
        })
    }

    /// Whether any node takes drags from other apps.
    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
    pub(crate) fn has_data_drop_targets(&self) -> bool {
        !self.index.data_drop_targets.is_empty()
    }

    /// What a drop on `target` does with a drag carrying `kinds` that allows `effects`: the
    /// target's `dropEffect` when the source allows it; files elsewhere are copied (a
    /// `fileDrop` without target); anything else is refused.
    fn drop_effect_on(
        &self,
        target: Option<&str>,
        kinds: DragKinds,
        effects: DropEffects,
    ) -> DropEffect {
        match target.and_then(|id| self.entries.get(id)) {
            Some(entry) => {
                let wanted = entry.node.extra().drop_effect.unwrap_or(DropEffect::Copy);
                if wanted.bit() & effects != 0 {
                    wanted
                } else {
                    DropEffect::None
                }
            }
            None if kinds.files => DropEffect::first_of(effects),
            None => DropEffect::None,
        }
    }

    /// A drag from another app entered the window or moved over it, at `point` (logical px):
    /// `fileDragLeave`/`fileDragEnter` and `dataDragLeave`/`dataDragEnter` as the targets under
    /// it change, else `dataDragOver` on the data drop target it moved over.
    pub fn system_drag_over(
        &mut self,
        point: (f64, f64),
        kinds: DragKinds,
        effects: DropEffects,
        paths: &[String],
    ) -> Vec<Event> {
        let over = self.data_drop_target_at(point);
        let file_over = kinds
            .files
            .then(|| self.file_drop_target_at(point))
            .flatten();
        let mut events = vec![];
        let drag = self.system_drag.get_or_insert_with(|| SystemDrag {
            point,
            kinds,
            effects,
            paths: paths.to_vec(),
            over: None,
            file_over: None,
        });
        let moved = drag.point != point;
        drag.point = point;
        drag.kinds = kinds;
        drag.effects = effects;
        if drag.paths != paths {
            drag.paths = paths.to_vec();
        }
        if drag.file_over != file_over {
            if let Some(id) = drag.file_over.take() {
                events.push(json_event!({"type":"fileDragLeave", "id":id}));
            }
            if let Some(id) = &file_over {
                events.push(json_event!({"type":"fileDragEnter", "id":id, "paths":drag.paths}));
            }
            drag.file_over = file_over;
        }
        if drag.over != over {
            if let Some(id) = drag.over.take() {
                events.push(json_event!({"type":"dataDragLeave", "id":id}));
            }
            if let Some(id) = &over {
                events.push(json_event!({
                    "type":"dataDragEnter", "id":id, "x":point.0, "y":point.1,
                    "types":kinds.names(), "effects":effect_names(effects)
                }));
            }
            drag.over = over;
        } else if moved && let Some(id) = &drag.over {
            events.push(json_event!({"type":"dataDragOver", "id":id, "x":point.0, "y":point.1}));
        }
        self.arm_auto_scroll();
        events
    }

    /// The drag from another app left the window or was cancelled.
    pub fn system_drag_leave(&mut self) -> Vec<Event> {
        let Some(drag) = self.system_drag.take() else {
            return vec![];
        };
        drag.file_over
            .map(|id| json_event!({"type":"fileDragLeave", "id":id}))
            .into_iter()
            .chain(
                drag.over
                    .map(|id| json_event!({"type":"dataDragLeave", "id":id})),
            )
            .collect()
    }

    /// What a drop now would do, for the system's cursor (`None` when no drag is over the window).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn system_drop_effect(&self) -> DropEffect {
        self.system_drag.as_ref().map_or(DropEffect::None, |drag| {
            self.drop_effect_on(drag.over.as_deref(), drag.kinds, drag.effects)
        })
    }

    /// The drag was dropped at `point` with `data` (`image`: its pixels): `fileDrop` for files
    /// (without `id` outside every file drop target), and `dataDrop` on the data drop target
    /// under it unless it refuses the drop. Answers the effect the drop took.
    pub fn system_drop(
        &mut self,
        point: (f64, f64),
        data: &crate::protocol::DragData,
        effects: DropEffects,
        image: Option<DroppedImage<'_>>,
    ) -> (Vec<Event>, DropEffect) {
        let kinds = DragKinds {
            image: data.image.is_some() || image.is_some(),
            ..DragKinds::of(data)
        };
        let over = self.data_drop_target_at(point);
        let file_over = kinds
            .files
            .then(|| self.file_drop_target_at(point))
            .flatten();
        let effect = self.drop_effect_on(over.as_deref(), kinds, effects);
        let taker = over.filter(|_| effect != DropEffect::None);
        let mut events = vec![];
        if let Some(drag) = self.system_drag.take() {
            if let Some(id) = drag.file_over.filter(|id| Some(id) != file_over.as_ref()) {
                events.push(json_event!({"type":"fileDragLeave", "id":id}));
            }
            // A target the drag was over hears it leave unless it takes the drop.
            if let Some(id) = drag.over.filter(|id| Some(id) != taker.as_ref()) {
                events.push(json_event!({"type":"dataDragLeave", "id":id}));
            }
        }
        if kinds.files {
            let mut drop = json!({"type":"fileDrop", "paths":data.paths, "x":point.0, "y":point.1});
            if let Some(id) = &file_over {
                drop["id"] = json!(id);
            }
            events.push(drop.into());
        }
        if let Some(id) = taker {
            let mut drop = json!({
                "type":"dataDrop", "id":id, "x":point.0, "y":point.1, "effect":effect.name()
            });
            if let Some(text) = &data.text {
                drop["text"] = json!(text);
            }
            if kinds.urls {
                drop["urls"] = json!(data.urls);
            }
            if kinds.files {
                drop["paths"] = json!(data.paths);
            }
            if let Some(image) = image {
                drop["image"] = json!({
                    "width":image.width, "height":image.height, "rgba":(image.bytes)(image.rgba)
                });
            }
            events.push(drop.into());
        }
        (events, effect)
    }

    /// A scripted drag from another app (the `input` command's `dragOver`, `drop` and
    /// `dragLeave`), handled as the platform's would be; `bytes` makes an event value of a
    /// dropped image's pixels.
    pub fn scripted_system_drag(
        &mut self,
        action: &str,
        point: (f64, f64),
        data: Option<&crate::protocol::DragData>,
        effects: &[String],
        bytes: impl Fn(&[u8]) -> Value,
    ) -> Result<Vec<Event>, String> {
        let empty = crate::protocol::DragData::default();
        let data = data.unwrap_or(&empty);
        let effects = effects_named(effects);
        Ok(match action {
            "dragOver" => self.system_drag_over(point, DragKinds::of(data), effects, &data.paths),
            "drop" => {
                let decoded = data.image.as_deref().map(image_source_rgba).transpose()?;
                let image = decoded.as_ref().map(|(width, height, rgba)| DroppedImage {
                    width: *width,
                    height: *height,
                    rgba,
                    bytes: &bytes,
                });
                self.system_drop(point, data, effects, image).0
            }
            _ => self.system_drag_leave(),
        })
    }

    /// A drag the held press makes: an element dragged in the window or a text selection.
    pub(super) fn press_dragging(&self) -> bool {
        self.pointer_drag.as_ref().is_some_and(|drag| drag.active)
            || self.text_dragging
            || self.static_text_dragging
    }

    /// A drag that scrolls an area near its edge: one a press makes, or a drag from another app
    /// over the window.
    fn auto_scroll_drag(&self) -> bool {
        self.press_dragging() || self.system_drag.is_some()
    }

    /// Starts the auto-scroll clock when a drag moved into a scroll area's edge.
    pub(super) fn arm_auto_scroll(&mut self) {
        if self.auto_scroll_at.is_none()
            && self.auto_scroll_drag()
            && self.auto_scroll_velocity().is_some()
        {
            self.auto_scroll_at = Some(self.motion_time_ms);
        }
    }

    /// The scroll areas a drag may scroll, innermost first: a text selection's own areas, else
    /// those under the drag's point.
    fn auto_scroll_areas(&self, point: (f64, f64)) -> (Vec<String>, bool) {
        let scrollable = |entry: &Entry| {
            matches!(entry.node.kind.as_str(), "scroll" | "textarea")
                && (entry.scroll_max > 0.0 || entry.scroll_max_x > 0.0)
        };
        let selection_node = if self.text_dragging {
            self.focused.clone()
        } else if self.static_text_dragging {
            self.static_selection
                .as_ref()
                .map(|selection| selection.focus_id.clone())
        } else {
            None
        };
        if let Some(id) = selection_node {
            let mut areas = vec![];
            let mut current = self.entries.get(&id);
            while let Some(entry) = current {
                if scrollable(entry) {
                    areas.push(entry.node.id.clone());
                }
                current = self
                    .entries
                    .parent_of(entry)
                    .and_then(|id| self.entries.get(id));
            }
            return (areas, true);
        }
        let (x, y) = point;
        let modal = self.active_modal();
        let mut areas: Vec<(usize, String)> = self
            .entries
            .iter()
            .filter(|(_, entry)| scrollable(entry))
            .filter(|(id, _)| {
                self.auto_scroll_clip(id)
                    .is_some_and(|rect| x >= rect.x0 && x < rect.x1 && y >= rect.y0 && y < rect.y1)
            })
            .filter(|(id, _)| {
                !self.blocked(id) && modal.is_none_or(|modal| self.is_descendant_of(id, modal))
            })
            .map(|(id, entry)| {
                let depth =
                    std::iter::successors(entry.parent, |&key| self.entries[key].parent).count();
                (depth, id.clone())
            })
            .collect();
        areas.sort_by_key(|area| std::cmp::Reverse(area.0));
        (areas.into_iter().map(|(_, id)| id).collect(), false)
    }

    /// Where `id` shows: its box cut by every scroll area holding it and by the window.
    fn auto_scroll_clip(&self, id: &str) -> Option<BoxRect> {
        let mut rect = self.visible_rect(id)?;
        let mut current = self.entries.parent_of(self.entries.get(id)?);
        while let Some(parent) = current {
            let entry = self.entries.get(parent)?;
            if entry.node.kind == "scroll" {
                rect = rect.intersect(self.visible_rect(parent)?);
            }
            current = self.entries.parent_of(entry);
        }
        let (left, top, width, height) = self.viewport;
        if width > 0.0 && height > 0.0 {
            rect = rect.intersect(BoxRect::new(
                f64::from(left),
                f64::from(top),
                f64::from(left + width),
                f64::from(top + height),
            ));
        }
        (rect.width() > 0.0 && rect.height() > 0.0).then_some(rect)
    }

    /// The scroll area the drag scrolls now and how fast (px/s on each axis).
    fn auto_scroll_velocity(&self) -> Option<(String, Vec2)> {
        let point = match &self.system_drag {
            Some(drag) => drag.point,
            None => self.mouse,
        };
        let (areas, outside) = self.auto_scroll_areas(point);
        areas.into_iter().find_map(|id| {
            let entry = self.entries.get(&id)?;
            let rect = self.auto_scroll_clip(&id)?;
            let vertical =
                !(entry.node.kind == "scroll" && entry.node.scroll_orientation == "horizontal");
            let horizontal =
                entry.node.kind != "scroll" || entry.node.scroll_orientation != "vertical";
            let inside_y = point.1 >= rect.y0 && point.1 < rect.y1;
            let inside_x = point.0 >= rect.x0 && point.0 < rect.x1;
            let vy = if vertical && (inside_x || outside) {
                edge_speed(
                    rect.y0,
                    rect.y1,
                    point.1,
                    entry.scroll,
                    entry.scroll_max,
                    outside,
                )
            } else {
                0.0
            };
            let vx = if horizontal && (inside_y || outside) {
                edge_speed(
                    rect.x0,
                    rect.x1,
                    point.0,
                    entry.scroll_x,
                    entry.scroll_max_x,
                    outside,
                )
            } else {
                0.0
            };
            (vx != 0.0 || vy != 0.0).then(|| (id, Vec2::new(vx, vy)))
        })
    }

    /// Scrolls the area a drag rests at the edge of, in frame steps up to the clock, and lets the
    /// drag see what moved under it; stops once no area scrolls (or the drag ended).
    pub(super) fn advance_auto_scroll(&mut self) {
        let Some(since) = self.auto_scroll_at else {
            return;
        };
        let now = self.motion_time_ms;
        let frame = self.motion_frame_ms.max(1.0);
        let mut left = (now - since).clamp(0.0, AUTO_SCROLL_CATCH_UP_MS);
        while left > 0.0 {
            let step = left.min(frame);
            left -= step;
            let Some((id, velocity)) = self
                .auto_scroll_drag()
                .then(|| self.auto_scroll_velocity())
                .flatten()
            else {
                self.auto_scroll_at = None;
                return;
            };
            let entry = &self.entries[&id];
            let (x, y) = (
                entry.scroll_x + velocity.x * step / 1000.0,
                entry.scroll + velocity.y * step / 1000.0,
            );
            let events = self.scroll_to_2d(&id, x, y);
            self.pending_layout_events.extend(events);
            let moved = match &self.system_drag {
                Some(drag) => {
                    let (point, kinds, effects, paths) =
                        (drag.point, drag.kinds, drag.effects, drag.paths.clone());
                    // The same point over moved content: what is under it now.
                    if let Some(drag) = self.system_drag.as_mut() {
                        drag.point = (f64::NAN, f64::NAN);
                    }
                    self.system_drag_over(point, kinds, effects, &paths)
                }
                None => self.pointer_move(self.mouse.0, self.mouse.1),
            };
            self.pending_motion_events.extend(moved);
        }
        self.auto_scroll_at = Some(now);
    }

    /// Whether a drag is scrolling an area now (it needs frames).
    pub(super) fn auto_scrolling(&self) -> bool {
        self.auto_scroll_at.is_some()
    }

    /// `id` as it shows on screen, cut to the window: straight RGBA rows `scale` device px per
    /// logical px (at most `max_side` px a side), and where its top-left corner is in the window
    /// (logical px). For an element dragged out to other apps.
    #[cfg_attr(
        not(any(target_os = "windows", target_os = "macos", test)),
        allow(dead_code)
    )]
    pub(crate) fn render_element(
        &mut self,
        id: &str,
        scale: f64,
        max_side: u32,
    ) -> Option<RenderedElement> {
        let rect = self.auto_scroll_clip(id)?;
        let scale = scale.max(0.1);
        let fit =
            (f64::from(max_side) / (rect.width() * scale).max(rect.height() * scale)).min(1.0);
        let scale = scale * fit;
        let width = (rect.width() * scale)
            .ceil()
            .clamp(1.0, f64::from(max_side)) as u16;
        let height = (rect.height() * scale)
            .ceil()
            .clamp(1.0, f64::from(max_side)) as u16;
        let mut context = vello_cpu::RenderContext::new(width, height);
        let mut resources = vello_cpu::Resources::new();
        let mut images = std::collections::HashMap::new();
        {
            let mut target =
                crate::paint::CpuPaintTarget::new(&mut context, &mut resources, &mut images);
            {
                let mut shifted = crate::paint::TransformTarget::new(&mut target);
                shifted.push_transform(Affine::translate((-rect.x0 * scale, -rect.y0 * scale)));
                #[cfg(target_os = "windows")]
                {
                    self.icon_frames.apart = true;
                }
                self.paint(scale, &mut shifted);
                #[cfg(target_os = "windows")]
                {
                    self.icon_frames.apart = false;
                }
            }
            target.finish();
        }
        // Painted apart from the window's frames: the next one paints everything again.
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        context.flush();
        let mut rgba = vec![0u8; usize::from(width) * usize::from(height) * 4];
        let pixmap = vello_cpu::PixmapMut::new(width, height, &mut rgba)?;
        context.render(pixmap, &mut resources);
        crate::canvas::unpremultiply(&mut rgba);
        Some(RenderedElement {
            width: u32::from(width),
            height: u32::from(height),
            rgba,
            x: rect.x0,
            y: rect.y0,
            scale,
        })
    }
}

/// An element's pixels (`Tree::render_element`).
#[cfg_attr(
    not(any(target_os = "windows", target_os = "macos", test)),
    allow(dead_code)
)]
pub(crate) struct RenderedElement {
    pub width: u32,
    pub height: u32,
    /// Straight (not premultiplied) RGBA rows.
    pub rgba: Vec<u8>,
    /// Its top-left corner in the window, logical px.
    pub x: f64,
    pub y: f64,
    /// Device px per logical px in `rgba`.
    pub scale: f64,
}

/// A dropped image's straight RGBA rows, and what makes an event value of them (a byte handle
/// the host must take): made only for a `dataDrop` that is sent.
pub struct DroppedImage<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
    pub bytes: &'a dyn Fn(&[u8]) -> Value,
}

/// An image source's pixels as straight RGBA rows: its width, height and bytes.
pub(crate) fn image_source_rgba(source: &ImageSource) -> Result<(u32, u32, Vec<u8>), String> {
    let image = image_load::image_source_data(source)?;
    let mut rgba = image.data.data().to_vec();
    if image.alpha_type == ImageAlphaType::AlphaPremultiplied {
        crate::canvas::unpremultiply(&mut rgba);
    }
    Ok((image.width, image.height, rgba))
}
