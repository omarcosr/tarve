//! `<Surface onSurface native frames>` (packages/core/src/surface.ts): a native `surface` box
//! another renderer presents into (a swap chain under the UI, GL images, pictures the UI
//! composes, or an X11 child window). `onSurface` hears it get `ready` (with the handle a producer
//! presents through), `resize`, `frame` and `destroyed`; `use_app().surface(id)` presents into
//! it. `<surface>` (elements/surface.rs) is the same node.
use crate::dom::attr::AttrDef;
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::surface::props;
use crate::view::View;
pub use tarve_native::host::SurfaceEvent;

pub(crate) static NATIVE: AttrDef = AttrDef { name: "native", apply: |value, node| node.native = value.as_bool() };
pub(crate) static FRAMES: AttrDef = AttrDef { name: "frames", apply: |value, node| node.extra_mut().frames = value.as_bool() };

/// The props of a surface (`Surface`, `<surface>`), as the `SURFACE` table of `$tag`'s builder.
macro_rules! surface_props {
    ($tag:ty) => {
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => SURFACE {
                /// It got `ready` (the handle a producer presents through), was resized, is due a
                /// `frame`, or went.
                pub fn onSurface(self, f: impl FnMut($crate::components::SurfaceEvent) + 'static) -> Self {
                    self.element().on($crate::event::ON_SURFACE, f);
                    self
                }

                /// Linux on X11: an `X11Window` child the producer draws into (above the UI).
                pub fn native(self, native: impl $crate::props::IntoProp<$crate::props::Prop<bool>>) -> Self {
                    self.element().attr(&$crate::components::surface::NATIVE, native.into_prop());
                    self
                }

                /// `TarveFrames` whatever the renderer: pictures the UI composes in its frame.
                pub fn frames(self, frames: impl $crate::props::IntoProp<$crate::props::Prop<bool>>) -> Self {
                    self.element().attr(&$crate::components::surface::FRAMES, frames.into_prop());
                    self
                }
            }
        }
    };
}
pub(crate) use surface_props;

tag!(SurfaceTag, "Surface", Kind::block("Surface", "surface"), [SURFACE, OWN]);

surface_props!(SurfaceTag);

pub type SurfaceProps = ElementProps<SurfaceTag>;

#[allow(non_snake_case)]
pub fn Surface(props: SurfaceProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<SurfaceTag> => OWN {
        /// Drawn over the picture (controls, subtitles), except over an `X11Window`.
        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use crate::testing::Headless;
    use tarve_native::host::Event;

    #[test]
    fn it_is_a_focus_target_and_hears_its_events() {
        let heard = signal(String::new());
        let mut app = Headless::new(
            move || {
                view! {
                    <Surface id="video" frames focusable native={false} onSurface={move |event: SurfaceEvent| heard.set(format!("{} {}x{}", event.event, event.width, event.height))} />
                }
            },
            None,
        );
        let node = app.node("video").unwrap();
        assert!(node.extra().frames && node.focus_target && !node.native);
        let ready = SurfaceEvent {
            event: "ready",
            handle: Some("7".into()),
            handle_type: Some("TarveFrames"),
            height: 90,
            id: "video".into(),
            message: None,
            scale: 1.5,
            width: 160,
        };
        app.send(Event::Surface(ready), false);
        assert_eq!(heard.get_untracked(), "ready 160x90");
    }
}
