//! `<surface>`: a box another renderer presents into, as `Surface` (components/surface.rs).
use crate::components::surface::surface_props;
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::surface::props;
use crate::view::View;

tag!(SurfaceEl, "surface", Kind::block("surface", "surface"), [SURFACE, OWN]);

surface_props!(SurfaceEl);

/// A box another renderer presents into.
pub fn surface(props: ElementProps<SurfaceEl>) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<SurfaceEl> => OWN {
        pub fn children(self, children: impl View) -> Self {
            self.eager_children(children)
        }
    }
}
