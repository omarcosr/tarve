//! `<Drawer open side size title description closeOnOverlay closeOnEscape showClose onOpenChange>`
//! (packages/core/src/advanced-controls.ts): a Sheet from the bottom (`side`), 320 high (`size`)
//! unless told otherwise. A numeric `size` must be greater than zero.
use super::sheet::{OVERLAY, SheetState, sheet};
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::props::{Callback, ChildrenFn, IntoProp, Prop};
use crate::style::StyleValue;
use crate::surface::props;
use crate::view::View;

tag!(DrawerTag, "Drawer", Kind { defaults: Some(|_| OVERLAY.clone()), ..Kind::block("Drawer", "pressable") }, [OWN], state = SheetState);

pub type DrawerProps = ElementProps<DrawerTag>;

props! {
    impl ElementProps<DrawerTag> => OWN {
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// The edge it comes from (`bottom`).
        ["bottom", "left", "right", "top"]
        pub fn side(mut self, side: impl IntoProp<Prop<String>>) -> Self {
            self.state.side = Some(side.into_prop());
            self
        }

        /// Its height from the top or bottom, its width from the left or right (320).
        ["auto"]
        pub fn size(mut self, size: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.state.size = Some(size.into_prop());
            self
        }

        pub fn title(mut self, title: impl IntoProp<Prop<String>>) -> Self {
            self.state.title = Some(title.into_prop());
            self
        }

        pub fn description(mut self, description: impl IntoProp<Prop<String>>) -> Self {
            self.state.description = Some(description.into_prop());
            self
        }

        /// A press on the overlay closes it (by default).
        pub fn closeOnOverlay(mut self, close: impl IntoProp<Prop<bool>>) -> Self {
            self.state.close_on_overlay = Some(close.into_prop());
            self
        }

        /// Escape closes it (by default).
        pub fn closeOnEscape(mut self, close: impl IntoProp<Prop<bool>>) -> Self {
            self.state.close_on_escape = Some(close.into_prop());
            self
        }

        /// A close button in its corner (by default).
        pub fn showClose(mut self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.state.show_close = Some(show.into_prop());
            self
        }

        /// It asks to close (`false`).
        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        pub fn children<V: View>(mut self, children: impl Fn() -> V + 'static) -> Self {
            self.state.children = Some(ChildrenFn::new(children));
            self
        }
    }
}

fn checked(size: StyleValue) -> StyleValue {
    if let StyleValue::Number(number) = size {
        assert!(number.is_finite() && number > 0.0, "tarve: Drawer size must be greater than zero");
    }
    size
}

#[allow(non_snake_case)]
pub fn Drawer(props: DrawerProps) -> Node {
    props.render(|root, mut state| {
        state.side = Some(Prop::given_or(state.side.take(), "bottom".to_string()));
        state.size = Some(Prop::given_or(state.size.take(), StyleValue::from(320)).map(checked));
        sheet(root, state)
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::style::StyleValue;
    use crate::testing::Headless;
    use serde_json::json;

    #[test]
    fn it_comes_from_the_bottom_320_high_and_closes() {
        let mut app = Headless::new(
            || {
                let open = signal(true);
                view! {
                    <Drawer id="d" open={open} title="Drawer" onOpenChange={move |next| open.set(next)}>
                        <Text>"Body"</Text>
                    </Drawer>
                }
            },
            None,
        );
        let panel = app.node("d-content").unwrap();
        assert_eq!(panel.style.to_json().get("bottom"), Some(&json!(0)));
        assert_eq!(panel.style.to_json().get("height"), Some(&json!(320)));
        assert_eq!(panel.style.to_json().get("width"), Some(&json!("100%")));
        app.send(tarve_native::host::Event::Click(tarve_native::host::Click::of("d-close")), false);
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("d-content").is_none());
    }

    #[test]
    fn side_and_size_follow_their_signals() {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let (side, size) = (signal("bottom".to_string()), signal(StyleValue::from(200)));
                handle.set(Some((side, size)));
                view! { <Drawer id="d" open side={side} size={size}><Text>"Body"</Text></Drawer> }
            },
            None,
        );
        let (side, size) = slot.get().unwrap();
        side.set("left".to_string());
        size.set(StyleValue::from(280));
        app.advance(std::time::Duration::ZERO);
        super::super::resizable::tests::same_as_fresh(app, &["d", "d-content"], || {
            view! { <Drawer id="d" open side="left" size={280}><Text>"Body"</Text></Drawer> }
        });
    }

    #[test]
    fn left_out_its_side_and_size_are_its_own_defaults() {
        use crate::components::sheet::assert_follows;
        assert_follows(None, Some(String::from("left")), |side: Prop<Option<String>>| {
            view! { <Drawer id="d" open side={Prop::maybe(move || side.get())}><Text>"Body"</Text></Drawer> }
        });
        assert_follows(None, Some(StyleValue::from(200)), |size: Prop<Option<StyleValue>>| {
            view! { <Drawer id="d" open size={Prop::maybe_or(move || size.get(), StyleValue::from(1))}><Text>"Body"</Text></Drawer> }
        });
        let mut app = Headless::new(|| view! { <Drawer id="d" open side={Prop::maybe(|| None::<String>)}><Text>"Body"</Text></Drawer> }, None);
        let panel = app.node("d-content").unwrap();
        assert_eq!(panel.style.to_json().get("bottom"), Some(&json!(0)));
        assert_eq!(panel.style.to_json().get("height"), Some(&json!(320)));
    }

    #[test]
    #[should_panic(expected = "Drawer size must be greater than zero")]
    fn a_size_of_zero_is_refused() {
        let _app = Headless::new(|| view! { <Drawer open size={0}><Text>"Body"</Text></Drawer> }, None);
    }
}
