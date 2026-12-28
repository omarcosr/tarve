//! Pixel scrolling (a finger on Android, a touchpad): each axis goes to the nearest scroll
//! area under the pointer that scrolls along it, as in a browser. A vertical swipe over a
//! horizontal shelf scrolls the page; only a mouse wheel's notches turn vertical into
//! horizontal over a horizontal-only area (`wheel_2d`).
use super::*;

/// Which axes a node scrolls along: (horizontal, vertical).
pub(super) fn axes(node: &Node) -> (bool, bool) {
    match node.kind.as_str() {
        "textarea" => (false, true),
        "code" => (true, false),
        "scroll" => match node.scroll_orientation.as_str() {
            "horizontal" => (true, false),
            "both" => (true, true),
            _ => (false, true),
        },
        _ => (false, false),
    }
}

impl Tree {
    /// Puts the pointer at (x, y) for the scroll events that follow without hovering anything
    /// (a finger on a touch screen).
    #[cfg_attr(
        not(any(target_os = "android", target_os = "windows")),
        allow(dead_code)
    )]
    pub(crate) fn place_pointer(&mut self, x: f64, y: f64) {
        self.mouse = (x, y);
        self.pointer_hovers = false;
    }

    /// The axes, (horizontal, vertical), along which a finger moving from the pointer drags
    /// what is under it (a slider or a splitter along its orientation; a `draggable` or a
    /// desktop window's TitleBar every way); a swipe along neither scrolls.
    #[cfg_attr(
        not(any(target_os = "android", target_os = "windows")),
        allow(dead_code)
    )]
    pub(crate) fn drag_axes_at_pointer(&mut self) -> (bool, bool) {
        // A touch selection handle drags every way.
        if self.touch_select.is_some() && self.touch_handle_at_pointer() {
            return (true, true);
        }
        let mut id = self.hit_root(false);
        // The TitleBar itself, as the press that moves the window (`App::titlebar_pressed`): a
        // control inside it (a strip of tabs) still scrolls, and so does a list in its open
        // area (a widget's body).
        if cfg!(target_os = "windows")
            && let Some(region) = id.as_deref().filter(|id| {
                self.entries
                    .get(*id)
                    .is_some_and(|entry| entry.node.drag_region)
            })
        {
            let drags = !self.scrolls_inside(region);
            return (drags, drags);
        }
        while let Some(current) = id {
            let Some(entry) = self.entries.get(&current) else {
                return (false, false);
            };
            if matches!(entry.node.kind.as_str(), "slider" | "splitter") {
                let vertical = entry
                    .node
                    .extra()
                    .control
                    .as_ref()
                    .is_some_and(|control| control.orientation == "vertical");
                return (!vertical, vertical);
            }
            // A `draggable` names no axis: it goes any way (a card to another column).
            if entry.node.draggable {
                return (true, true);
            }
            id = self.entries.parent_id(entry);
        }
        (false, false)
    }

    /// A scroll area under the pointer, inside `region`, with room to scroll.
    fn scrolls_inside(&self, region: &str) -> bool {
        let Some(mut current) = self.hit_root(true) else {
            return false;
        };
        if self
            .entries
            .get(&current)
            .is_none_or(|entry| entry.scroll_max <= 0.0 && entry.scroll_max_x <= 0.0)
        {
            return false;
        }
        loop {
            if current == region {
                return true;
            }
            let Some(parent) = self
                .entries
                .get(&current)
                .and_then(|entry| self.entries.parent_id(entry))
            else {
                return false;
            };
            current = parent;
        }
    }

    /// A text block under the pointer that scrolls its own long lines took the delta.
    pub(super) fn wheel_markdown(&mut self, delta_x: f64, delta_y: f64) -> bool {
        let Some(id) = self.hit_root(false) else {
            return false;
        };
        let Some(entry) = self
            .entries
            .get(&id)
            .filter(|entry| entry.node.kind == "markdown")
        else {
            return false;
        };
        let pad = entry.node.insets(StyleKey::Padding);
        let border = entry.node.insets(StyleKey::BorderWidth);
        let Some(rect) = self.visible_rect(&id) else {
            return false;
        };
        let width =
            (rect.width() - f64::from(pad[1] + pad[3] + border[1] + border[3])).max(0.0) as f32;
        let y = (self.mouse.1 - rect.y0 - f64::from(pad[0] + border[0])) as f32;
        let delta = if delta_x.abs() > f64::EPSILON {
            delta_x
        } else {
            delta_y
        };
        if self
            .text
            .scroll_markdown_block(self.key_of(&id), y, width, delta as f32)
        {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
            return true;
        }
        false
    }

    /// The nearest scroll area from `id` up that scrolls along an axis and has room to.
    fn scroller_for(&self, mut id: Option<String>, horizontal: bool) -> Option<String> {
        while let Some(current) = id {
            let entry = self.entries.get(&current)?;
            let (x, y) = axes(&entry.node);
            let room = if horizontal {
                entry.scroll_max_x
            } else {
                entry.scroll_max
            };
            if (if horizontal { x } else { y }) && room > 0.0 {
                return Some(current);
            }
            id = self.entries.parent_id(entry);
        }
        None
    }

    /// A mouse wheel notch (a line delta, not a touchpad's pixels): the vertical
    /// scroll area under the pointer eases to its new offset over a few frames
    /// instead of jumping, and notches that follow extend the trip from where
    /// the last one was headed. Everything else scrolls as `wheel_2d`.
    pub fn wheel_notch(&mut self, delta_x: f64, delta_y: f64) -> Vec<Event> {
        let over_markdown = self
            .hit_root(false)
            .and_then(|id| self.entries.get(&id))
            .is_some_and(|entry| entry.node.kind == "markdown");
        if delta_x.abs() <= f64::EPSILON
            && delta_y.abs() > f64::EPSILON
            && !over_markdown
            && let Some(id) = self.hit_root(true)
            && let Some(entry) = self.entries.get(&id)
            && (entry.node.kind == "textarea"
                || (entry.node.kind == "scroll" && entry.node.scroll_orientation != "horizontal"))
        {
            // A text area eases through wheel notches like a scroll view (its speed is 1).
            let speed = if entry.node.kind == "scroll" {
                entry.node.extra().scroll_speed
            } else {
                1.0
            };
            let to = (self.wheel_target(&id, entry.scroll) + delta_y * speed)
                .clamp(0.0, entry.scroll_max.max(0.0));
            self.ease_scroll_to(id, to);
            return vec![];
        }
        self.wheel_2d(delta_x, delta_y)
    }

    /// Where the wheel notches easing `id` are headed, else `scroll`, where it is.
    pub(super) fn wheel_target(&self, id: &str, scroll: f64) -> f64 {
        self.scroll_animations
            .get(id)
            .filter(|animation| animation.wheel)
            .map_or(scroll, |animation| animation.to)
    }

    /// Eases `id` vertically to `to` as a wheel notch does: over the next frames, leaving at the
    /// speed it already moves. The user's own scrolling takes over from every smooth scrollTo;
    /// other areas' wheel and key easing goes on.
    pub(super) fn ease_scroll_to(&mut self, id: String, to: f64) {
        let velocity = self
            .scroll_animations
            .get(&id)
            .map_or(0.0, |animation| animation.at(self.motion_time_ms).1);
        let from = self.entries[&id].scroll;
        self.scroll_animations
            .retain(|other, animation| animation.wheel && *other != id);
        if (to - from).abs() > 1e-6 {
            self.scroll_animations.insert(
                id,
                ScrollAnimation {
                    from,
                    to,
                    start_ms: f64::NAN,
                    duration_ms: wheel_ease_ms(to - from, velocity),
                    wheel: true,
                    carry: 0.0,
                    to_end: false,
                },
            );
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
    }

    /// The wheel notches of a frame, summed per axis (`App::flush_wheel`): each axis applies as
    /// a notch of its own, so a touchpad's diagonal neither loses its vertical part over a
    /// sideways area or a text block nor skips the vertical easing.
    pub fn wheel_notches(&mut self, delta_x: f64, delta_y: f64) -> Vec<Event> {
        let mut events = Vec::new();
        if delta_y.abs() > f64::EPSILON {
            events.extend(self.wheel_notch(0.0, delta_y));
        }
        if delta_x.abs() > f64::EPSILON {
            events.extend(self.wheel_notch(delta_x, 0.0));
        }
        events
    }

    /// A touchpad's or a finger's scroll that arrived `at` (how long it paused after the last
    /// one: unknown without it); `ended` (the input lifted) lets overscroll spring back.
    pub fn wheel_pixels(
        &mut self,
        delta_x: f64,
        delta_y: f64,
        ended: bool,
        at: Option<std::time::Instant>,
    ) -> Vec<Event> {
        let events = self.wheel_pixels_by(delta_x, delta_y, at);
        if ended {
            self.end_wheel_gesture();
        }
        self.touch_scrolled(ended);
        events
    }

    /// A new pixel-scroll gesture begins: its first event picks the areas it scrolls.
    pub fn begin_wheel_gesture(&mut self) {
        self.wheel_latch = None;
    }

    /// The pixel-scroll gesture lifted: the next picks its areas afresh, and overscroll springs back.
    pub fn end_wheel_gesture(&mut self) {
        self.wheel_latch = None;
        self.release_overscroll();
    }

    /// The nearest area from `id` up that can still move along an axis in the delta's
    /// direction; the nearest with any room when none can (it takes the overscroll bump).
    fn scroller_toward(&self, id: Option<String>, horizontal: bool, delta: f64) -> Option<String> {
        let mut current = id.clone();
        while let Some(candidate) = self.scroller_for(current, horizontal) {
            let entry = &self.entries[&candidate];
            let (offset, max) = if horizontal {
                (entry.scroll_x, entry.scroll_max_x)
            } else {
                (entry.scroll, entry.scroll_max)
            };
            if (delta > 0.0 && offset < max - 0.5) || (delta < 0.0 && offset > 0.5) {
                return Some(candidate);
            }
            current = self.entries.parent_id(entry);
        }
        self.scroller_for(id, horizontal)
    }

    fn wheel_pixels_by(
        &mut self,
        delta_x: f64,
        delta_y: f64,
        at: Option<std::time::Instant>,
    ) -> Vec<Event> {
        self.scroll_animations.clear();
        if self.wheel_markdown(delta_x, delta_y) {
            return vec![];
        }
        // Touchpads that report no gesture phases: a pause between arrivals ends the gesture
        // (a turn the app held scrolls late, but came on time).
        if let (Some(now), Some(last)) = (at, self.wheel_latch_at)
            && now.saturating_duration_since(last) > std::time::Duration::from_millis(300)
        {
            self.wheel_latch = None;
        }
        if at.is_some() {
            self.wheel_latch_at = at;
        }
        if self.wheel_latch.is_none() {
            let under = self.hit_root(true);
            self.wheel_moved = [false; 2];
            self.fling_taken.clear();
            self.wheel_latch = Some([
                self.scroller_toward(under.clone(), true, delta_x),
                self.scroller_toward(under, false, delta_y),
            ]);
        }
        let latch = self.wheel_latch.clone().unwrap_or_default();
        let mut events = Vec::new();
        for (axis, (horizontal, delta)) in
            [(true, delta_x), (false, delta_y)].into_iter().enumerate()
        {
            if delta.abs() <= f64::EPSILON {
                continue;
            }
            let Some(id) = latch[axis]
                .clone()
                .filter(|id| self.entries.contains_key(id))
            else {
                continue;
            };
            self.wheel_moved[axis] = true;
            // The user's input after a `scrollTo` wins: the fling carries on from here.
            self.fling_taken.retain(|taken| *taken != id);
            let entry = &self.entries[&id];
            let speed = if entry.node.kind == "scroll" {
                entry.node.extra().scroll_speed
            } else {
                1.0
            };
            events.extend(self.scroll_with_overscroll(&id, horizontal, delta * speed));
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: &str, kind: &str, style: Value, children: Vec<Node>) -> Node {
        serde_json::from_value(json!({"id":id,"kind":kind,"style":style,"children":children}))
            .unwrap()
    }

    #[test]
    fn a_finger_drags_a_slider_along_it_and_a_card_any_way() {
        let card = |id: &str| {
            let mut card = node(
                id,
                "pressable",
                json!({"width":60,"height":40,"shrink":0}),
                vec![],
            );
            card.draggable = true;
            card
        };
        // A kanban board: cards stacked in columns move sideways to another column.
        let todo = node(
            "todo",
            "column",
            json!({"width":80,"height":100,"shrink":0}),
            vec![card("a"), card("b")],
        );
        let done = node(
            "done",
            "column",
            json!({"width":80,"height":100,"shrink":0}),
            vec![card("c")],
        );
        let board = node(
            "board",
            "row",
            json!({"width":200,"height":100,"shrink":0}),
            vec![todo, done],
        );
        let mut slider = node(
            "volume",
            "slider",
            json!({"width":200,"height":20,"shrink":0}),
            vec![],
        );
        slider.extra_mut().control =
            Some(serde_json::from_value(json!({"role":"slider","value":5})).unwrap());
        let mut tree = Tree::new(node("root", "window", json!({}), vec![board, slider]));
        tree.compute(240.0, 200.0).unwrap();
        tree.place_pointer(20.0, 20.0);
        assert_eq!(
            tree.drag_axes_at_pointer(),
            (true, true),
            "a card in a column drags sideways to the next column"
        );
        tree.place_pointer(20.0, 110.0);
        assert_eq!(
            tree.drag_axes_at_pointer(),
            (true, false),
            "a horizontal slider: a vertical swipe scrolls"
        );
    }

    #[test]
    fn a_fling_into_an_end_stops_with_a_bump_and_springs_back_at_once() {
        let cards = node(
            "cards",
            "view",
            json!({"width":600,"height":80,"shrink":0}),
            vec![],
        );
        let mut shelf = node(
            "shelf",
            "scroll",
            json!({"width":200,"height":80}),
            vec![cards],
        );
        shelf.scroll_orientation = "horizontal".into();
        let mut tree = Tree::new(node("root", "window", json!({}), vec![shelf]));
        tree.compute(240.0, 200.0).unwrap();
        tree.pointer_move(40.0, 30.0);
        tree.wheel_pixels(30.0, 0.0, false, None);
        tree.set_momentum(true);
        tree.wheel_pixels(-60.0, 0.0, false, None);
        tree.set_momentum(false);
        assert!(tree.take_momentum_hit_end());
        assert!(tree.overscroll_of("shelf").x < 0.0);
        tree.advance_motion(16.0);
        tree.advance_motion(400.0);
        assert_eq!(tree.overscroll_of("shelf").x, 0.0);
        assert!(!tree.take_momentum_hit_end());
    }

    #[test]
    fn a_scroll_to_of_the_area_a_fling_moves_stops_the_fling_and_only_that_one() {
        let feed = |id: &str| {
            let rows = node(
                &format!("{id}-rows"),
                "view",
                json!({"width":200,"height":1000,"shrink":0}),
                vec![],
            );
            node(id, "scroll", json!({"width":200,"height":100}), vec![rows])
        };
        let mut tree = Tree::new(node(
            "root",
            "window",
            json!({}),
            vec![feed("feed"), feed("other")],
        ));
        tree.compute(240.0, 300.0).unwrap();
        tree.pointer_move(40.0, 30.0);
        tree.wheel_pixels(0.0, 30.0, false, None);
        tree.set_momentum(true);
        tree.wheel_pixels(0.0, 40.0, false, None);
        tree.set_momentum(false);
        tree.request_scroll_to("other", None, Some(50.0), false)
            .unwrap();
        tree.compute(240.0, 300.0).unwrap();
        assert!(!tree.take_fling_taken(), "another area's scrollTo");
        tree.request_scroll_to("feed", None, Some(0.0), false)
            .unwrap();
        tree.compute(240.0, 300.0).unwrap();
        assert!(tree.take_fling_taken());
        assert!(!tree.take_fling_taken());
        // The next gesture picks its areas afresh: a scrollTo before it stops none of its flings.
        tree.request_scroll_to("feed", None, Some(10.0), false)
            .unwrap();
        tree.compute(240.0, 300.0).unwrap();
        tree.begin_wheel_gesture();
        tree.wheel_pixels(0.0, 30.0, false, None);
        assert!(!tree.take_fling_taken());
    }

    #[test]
    fn a_scroll_to_of_the_board_around_a_feed_leaves_the_feeds_vertical_fling_running() {
        let rows = node(
            "rows",
            "view",
            json!({"width":200,"height":1000,"shrink":0}),
            vec![],
        );
        let feed = node(
            "feed",
            "scroll",
            json!({"width":200,"height":100}),
            vec![rows],
        );
        let spare = node(
            "spare",
            "view",
            json!({"width":400,"height":100,"shrink":0}),
            vec![],
        );
        let columns = node(
            "columns",
            "row",
            json!({"width":600,"height":100,"shrink":0}),
            vec![feed, spare],
        );
        let mut board = node(
            "board",
            "scroll",
            json!({"width":200,"height":100}),
            vec![columns],
        );
        board.scroll_orientation = "horizontal".into();
        let mut tree = Tree::new(node("root", "window", json!({}), vec![board]));
        tree.compute(240.0, 300.0).unwrap();
        tree.pointer_move(40.0, 30.0);
        tree.wheel_pixels(0.0, 30.0, false, None);
        tree.set_momentum(true);
        tree.wheel_pixels(0.0, 40.0, false, None);
        tree.set_momentum(false);
        tree.request_scroll_to(
            "board",
            Some(crate::protocol::ScrollX::Offset(50.0)),
            None,
            false,
        )
        .unwrap();
        tree.compute(240.0, 300.0).unwrap();
        assert!(!tree.take_fling_taken(), "the board's scrollTo");
        tree.request_scroll_to("feed", None, Some(0.0), false)
            .unwrap();
        tree.compute(240.0, 300.0).unwrap();
        assert!(tree.take_fling_taken());
    }

    #[test]
    fn a_drag_after_a_scroll_to_keeps_its_fling_and_a_scroll_to_after_the_drag_stops_it() {
        let rows = node(
            "rows",
            "view",
            json!({"width":200,"height":1000,"shrink":0}),
            vec![],
        );
        let feed = node(
            "feed",
            "scroll",
            json!({"width":200,"height":100}),
            vec![rows],
        );
        let mut tree = Tree::new(node("root", "window", json!({}), vec![feed]));
        tree.compute(240.0, 300.0).unwrap();
        tree.pointer_move(40.0, 30.0);
        tree.wheel_pixels(0.0, 30.0, false, None);
        tree.request_scroll_to("feed", None, Some(0.0), false)
            .unwrap();
        tree.compute(240.0, 300.0).unwrap();
        tree.wheel_pixels(0.0, 20.0, false, None);
        assert!(
            !tree.take_fling_taken(),
            "the finger dragged on after the scrollTo"
        );
        tree.request_scroll_to("feed", None, Some(0.0), false)
            .unwrap();
        tree.compute(240.0, 300.0).unwrap();
        assert!(
            tree.take_fling_taken(),
            "the scrollTo came after the last drag movement"
        );
    }

    #[test]
    fn a_swipe_past_the_start_overscrolls_and_springs_back() {
        let cards = node(
            "cards",
            "view",
            json!({"width":600,"height":80,"shrink":0}),
            vec![],
        );
        let mut shelf = node(
            "shelf",
            "scroll",
            json!({"width":200,"height":80}),
            vec![cards],
        );
        shelf.scroll_orientation = "horizontal".into();
        let mut tree = Tree::new(node("root", "window", json!({}), vec![shelf]));
        tree.compute(240.0, 200.0).unwrap();
        tree.pointer_move(40.0, 30.0);
        tree.wheel_pixels(-30.0, 0.0, false, None);
        let pulled = tree.overscroll_of("shelf").x;
        assert!(pulled < 0.0 && pulled > -30.0, "{pulled}");
        assert_eq!(tree.entries["shelf"].scroll_x, 0.0);
        // Pulling back takes the overscroll first, then scrolls.
        tree.wheel_pixels(-pulled + 10.0, 0.0, false, None);
        assert_eq!(tree.overscroll_of("shelf").x, 0.0);
        assert!((tree.entries["shelf"].scroll_x - 10.0).abs() < 1e-6);
        tree.wheel_pixels(-40.0, 0.0, true, None);
        tree.advance_motion(16.0);
        tree.advance_motion(1000.0);
        assert_eq!(tree.overscroll_of("shelf").x, 0.0);
    }

    #[test]
    fn pixel_scroll_sends_each_axis_to_the_nearest_area_that_scrolls_along_it() {
        let cards = node(
            "cards",
            "view",
            json!({"width":600,"height":80,"shrink":0}),
            vec![],
        );
        let mut shelf = node(
            "shelf",
            "scroll",
            json!({"width":200,"height":80,"shrink":0}),
            vec![cards],
        );
        shelf.scroll_orientation = "horizontal".into();
        let tall = node(
            "tall",
            "view",
            json!({"width":200,"height":400,"shrink":0}),
            vec![],
        );
        let page = node(
            "page",
            "scroll",
            json!({"width":200,"height":150}),
            vec![shelf, tall],
        );
        let mut tree = Tree::new(node("root", "window", json!({}), vec![page]));
        tree.compute(240.0, 200.0).unwrap();
        tree.pointer_move(40.0, 30.0);

        tree.wheel_pixels(0.0, 50.0, false, None);
        assert_eq!(
            tree.entries["page"].scroll, 50.0,
            "a vertical swipe over the shelf scrolls the page"
        );
        assert_eq!(tree.entries["shelf"].scroll_x, 0.0);

        tree.pointer_move(40.0, 5.0);
        tree.wheel_pixels(70.0, 0.0, false, None);
        assert_eq!(
            tree.entries["shelf"].scroll_x, 70.0,
            "a sideways swipe scrolls the shelf"
        );
        assert_eq!(tree.entries["page"].scroll, 50.0);
    }

    #[test]
    fn a_swipe_keeps_its_scroll_area_while_content_slides_under_the_finger() {
        let lines = node(
            "lines",
            "view",
            json!({"width":200,"height":400,"shrink":0}),
            vec![],
        );
        let inner = node(
            "inner",
            "scroll",
            json!({"width":200,"height":100,"shrink":0}),
            vec![lines],
        );
        let top = node(
            "top",
            "view",
            json!({"width":200,"height":120,"shrink":0}),
            vec![],
        );
        let page = node(
            "page",
            "scroll",
            json!({"width":200,"height":150}),
            vec![top, inner],
        );
        let mut tree = Tree::new(node("root", "window", json!({}), vec![page]));
        tree.compute(240.0, 200.0).unwrap();
        // The finger starts over `top`; scrolling the page brings `inner` under it.
        tree.place_pointer(40.0, 20.0);
        tree.begin_wheel_gesture();
        for _ in 0..10 {
            tree.wheel_pixels(0.0, 20.0, false, None);
            tree.compute(240.0, 200.0).unwrap();
        }
        tree.wheel_pixels(0.0, 0.0, true, None);
        assert_eq!(
            tree.entries["inner"].scroll, 0.0,
            "the page's swipe never scrolls the inner area"
        );
        assert!((tree.entries["page"].scroll - tree.entries["page"].scroll_max).abs() < 1e-6);
        // A new swipe over the inner area scrolls it.
        tree.place_pointer(40.0, 100.0);
        tree.begin_wheel_gesture();
        tree.wheel_pixels(0.0, 30.0, true, None);
        assert_eq!(tree.entries["inner"].scroll, 30.0);
    }
}
