//! `<NativeSelect>` (packages/core/src/form-controls.ts): the Select, under the name of HTML's
//! native select. Its props and behaviour are Select's.
use super::select::{SelectProps, SelectTag};
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::Tag;
use crate::surface::TagInfo;

/// NativeSelect's surface: Select's props under its own name.
#[doc(hidden)]
pub struct NativeSelectTag;

impl Tag for NativeSelectTag {
    type State = ();
    const FORM_CONTROL: bool = true;

    fn kind() -> &'static Kind {
        <SelectTag as Tag>::kind()
    }

    const INFO: &'static TagInfo = &TagInfo { name: "NativeSelect", props: <SelectTag as Tag>::INFO.props };
}

pub type NativeSelectProps = SelectProps;

#[allow(non_snake_case)]
pub fn NativeSelect(props: NativeSelectProps) -> Node {
    super::Select(props)
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn is_a_select() {
        let chosen = signal(String::from("a"));
        let mut view = Headless::new(
            move || {
                view! {
                    <NativeSelect id="ns" value={move || chosen.get()} options={[{ value: "a", label: "Apple" }, { value: "b", label: "Banana" }]}
                        onValueChange={move |next| chosen.set(next)} />
                }
            },
            None,
        );
        let document = view.document();
        assert_eq!(document["root"]["children"][0]["children"][0]["control"]["role"], "select");
        assert_eq!(document["root"]["children"][0]["children"][0]["control"]["label"], "Apple");
    }
}
