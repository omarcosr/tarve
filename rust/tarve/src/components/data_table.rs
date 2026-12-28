//! `<DataTable>` (packages/core/src/extra-controls.ts): `<Table>` under another name, with its props.
use super::data_grid::Record;
use super::table::{TableState, render, table_props};
use super::virtual_list::ListEq;
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, Tag};
use crate::surface::TagInfo;
use std::marker::PhantomData;

/// The tag of a data table of `T`s.
#[doc(hidden)]
pub struct DataTableTag<T>(PhantomData<fn() -> T>);

impl<T: Record> Tag for DataTableTag<T> {
    type State = TableState<T>;

    fn kind() -> &'static Kind {
        <super::table::TableTag<T> as Tag>::kind()
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "DataTable",
        props: &[ElementProps::<Self>::COMMON, ElementProps::<Self>::BASE, ElementProps::<Self>::ARIA, ElementProps::<Self>::OWN],
    };
}

pub type DataTableProps<T> = ElementProps<DataTableTag<T>>;

table_props!(DataTableTag);

#[allow(non_snake_case)]
pub fn DataTable<T: Record + ListEq>(props: DataTableProps<T>) -> Node {
    render(props)
}

#[cfg(test)]
mod tests {
    use crate::components::{CellValue, Record};
    use crate::prelude::*;
    use crate::testing::Headless;

    // A row as `tarve::record!` writes it (which this crate's own modules cannot name): the options
    // type's `spread` goes unused here.
    #[allow(dead_code)]
    mod rows {
        crate::options! {
            #[derive(Clone, Debug, PartialEq)]
            pub struct Name { pub name: String }
        }
    }
    use rows::Name;

    impl Record for Name {
        fn field(&self, key: &str) -> CellValue<'_> {
            match key {
                "name" => (&self.name).into(),
                _ => CellValue::None,
            }
        }
    }

    impl crate::__private::HasField<{ crate::__private::key("name") }> for Name {
        type Value = String;
        fn get(&self) -> &String {
            &self.name
        }
    }

    #[test]
    fn it_is_a_table() {
        let mut view = Headless::new(
            || {
                view! {
                    <DataTable<Name> id="names" columns={[{ key: "name", header: "Name", accessor: "name" }]}
                        data={[{ name: "Ann" }]} rowKey={move |row: &Name, _| row.name.clone()} />
                }
            },
            None,
        );
        let document = view.document();
        let table = &document["root"]["children"][0];
        assert_eq!(table["kind"], "column");
        assert_eq!(table["children"][1]["id"], "names-row-Ann");
        assert_eq!(table["children"][1]["children"][0]["children"][0]["text"], "Ann");
    }

    #[test]
    fn its_empty_follows_a_signal() {
        use crate::components::sheet::assert_follows;
        assert_follows(2.0, 3.0, |empty: Prop<f64>| view! { <DataTable<()> id="t" columns={[{ key: "x", header: "X" }]} data={[]} empty={empty} /> });
        assert_follows(String::from("none"), String::from("nothing"), |empty| view! { <DataTable<()> id="t" columns={[{ key: "x", header: "X" }]} data={[]} empty={empty} /> });
    }
}
