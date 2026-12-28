//! `<DatePicker open month value placeholder min max weekStartsOn disabled isDateDisabled
//! formatValue onOpenChange onValueChange onMonthChange>` (packages/core/src/extra-controls.ts): a
//! button showing the picked date (`February 10, 2024`, or `formatValue`'s) that opens a Calendar
//! under it; picking a day closes it, as do a press outside and the button again. The app holds
//! `open`, `month` and `value`. `disabled` is the button's.
use super::Button;
use super::calendar::{Calendar, Inputs, MONTHS, parse_date};
use super::checkbox::prop_text;
use super::sheet::{app_id, part, with_id};
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::attrs::take_disabled;
use crate::elements::{ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{effect, untrack};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::follow;
use std::rc::Rc;
use std::sync::LazyLock;

type Format = Rc<dyn Fn(String) -> String>;

/// What a DatePicker's builder holds beside its element.
#[derive(Default)]
pub struct DatePickerState {
    open: Option<Prop<bool>>,
    month: Option<Prop<String>>,
    value: Option<Prop<String>>,
    placeholder: Option<Prop<String>>,
    min: Option<Prop<String>>,
    max: Option<Prop<String>>,
    week_starts_on: Option<Prop<i32>>,
    is_date_disabled: Option<Rc<dyn Fn(String) -> bool>>,
    format_value: Option<Format>,
    on_open_change: Option<Callback<bool>>,
    on_value_change: Option<Callback<String>>,
    on_month_change: Option<Callback<String>>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Position, "relative").with(StyleKey::Width, 270));
static TRIGGER: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, "100%").with(StyleKey::Justify, "start"));
static POPUP: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 42)
        .with(StyleKey::InsetInlineStart, 0)
        .with(StyleKey::ZIndex, 100)
        .with(StyleKey::PointerEvents, "block")
});

tag!(
    DatePickerTag,
    "DatePicker",
    Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("DatePicker", "view") },
    [OWN],
    state = DatePickerState
);

pub type DatePickerProps = ElementProps<DatePickerTag>;

props! {
    impl ElementProps<DatePickerTag> => OWN {
        /// Whether the calendar shows.
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// The month the calendar shows (`YYYY-MM`).
        pub fn month(mut self, month: impl IntoProp<Prop<String>>) -> Self {
            self.state.month = Some(month.into_prop());
            self
        }

        /// The picked date (`YYYY-MM-DD`; empty for none).
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// What the button shows while no date is picked ("Pick a date").
        pub fn placeholder(mut self, placeholder: impl IntoProp<Prop<String>>) -> Self {
            self.state.placeholder = Some(placeholder.into_prop());
            self
        }

        pub fn min(mut self, min: impl IntoProp<Prop<String>>) -> Self {
            self.state.min = Some(min.into_prop());
            self
        }

        pub fn max(mut self, max: impl IntoProp<Prop<String>>) -> Self {
            self.state.max = Some(max.into_prop());
            self
        }

        /// The weekday the weeks start on: 0 (Sunday, the default) to 6.
        [0, 1, 2, 3, 4, 5, 6]
        pub fn weekStartsOn(mut self, day: impl IntoProp<Prop<i32>>) -> Self {
            self.state.week_starts_on = Some(day.into_prop());
            self
        }

        /// Dates that may not be picked (`true`).
        pub fn isDateDisabled(mut self, test: impl Fn(String) -> bool + 'static) -> Self {
            self.state.is_date_disabled = Some(Rc::new(test));
            self
        }

        /// What the button shows for the picked date (`February 10, 2024` by default).
        pub fn formatValue<S: Into<String>>(mut self, format: impl Fn(String) -> S + 'static) -> Self {
            self.state.format_value = Some(Rc::new(move |date| format(date).into()));
            self
        }

        /// The button, a pick or a press outside asked to open (`true`) or close it.
        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        /// A day was picked.
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// The calendar asked for another month (`YYYY-MM`).
        pub fn onMonthChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_month_change = Some(Callback::new(f));
            self
        }

        /// It shows its button and calendar: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// `February 10, 2024` (extra-controls.ts `defaultDatePickerLabel`).
fn default_label(value: String) -> String {
    let date = parse_date(&value, "DatePicker value");
    format!("{} {}, {}", MONTHS[date.month as usize - 1], date.day, date.year)
}

/// A value given (`None` while it is left out); an empty one is a value, checked as TSX checks it.
fn given(prop: &Option<Prop<String>>) -> Option<String> {
    prop.as_ref().and_then(Prop::present)
}

#[allow(non_snake_case)]
pub fn DatePicker(props: DatePickerProps) -> Node {
    props.render(|root, state| {
        let DatePickerState {
            open,
            month,
            value,
            placeholder,
            min,
            max,
            week_starts_on,
            is_date_disabled,
            format_value,
            on_open_change,
            on_value_change,
            on_month_change,
        } = state;
        let (id, disabled) = (app_id(root.key()), take_disabled(root.key()).with_default(false));
        let open = Prop::given_or(open, false);
        let month = Prop::given_or(month, String::new());
        // The props are checked as TSX checks them on each render, the calendar closed too.
        {
            let (month, value, min, max, week_starts_on) = (month.clone(), value.clone(), min.clone(), max.clone(), week_starts_on.clone());
            let dynamic = month.is_dynamic() || [&value, &min, &max].into_iter().any(|prop| prop.as_ref().is_some_and(Prop::is_dynamic)) || week_starts_on.as_ref().is_some_and(Prop::is_dynamic);
            let check = move || {
                let week_starts_on = week_starts_on.as_ref().map_or(0, |day| day.get_or(0));
                Inputs::new(month.get(), given(&value), given(&min), given(&max), i64::from(week_starts_on));
            };
            if dynamic {
                effect(check);
            } else {
                check();
            }
        }
        let ask = Rc::new(move |next: bool| {
            if let Some(on_open_change) = &on_open_change {
                on_open_change.call(next);
            }
        });
        let trigger = {
            let (id, open, ask, disabled) = (part(&id, "trigger"), open.clone(), ask.clone(), disabled.clone());
            let format = format_value.unwrap_or_else(|| Rc::new(default_label));
            let placeholder = Prop::given_or(placeholder, "Pick a date".to_string());
            // TSX `value ? formatValue(value) : placeholder`.
            let label = Prop::given(value.clone())
                .zip(placeholder)
                .map(move |(value, placeholder)| value.filter(|value| !value.is_empty()).map_or(placeholder, |value| format(value)));
            create(Button, move |p| {
                with_id(p, id)
                    .variant("outline")
                    .disabled(disabled)
                    .onClick(move |_| ask(!untrack(|| open.get())))
                    .style(TRIGGER.clone())
                    .children(move || prop_text(label))
            })
        };
        let id = part(&id, "calendar");
        let calendar = move |(open, disabled): (bool, bool)| {
            if !open || disabled {
                return None;
            }
            let (id, month, value, min, max) = (id.clone(), month.clone(), value.clone(), min.clone(), max.clone());
            let (week_starts_on, is_date_disabled, ask) = (week_starts_on.clone(), is_date_disabled.clone(), ask.clone());
            let (on_value_change, on_month_change, close) = (on_value_change.clone(), on_month_change.clone(), ask.clone());
            Some(untrack(move || {
                create(Calendar, move |p| {
                    let p = with_id(p, id).portal(true).dismissOnOutside(true).onOutsideClick(move || close(false)).month(month);
                    let p = match value {
                        Some(value) => p.value(value),
                        None => p,
                    };
                    let p = match min {
                        Some(min) => p.min(min),
                        None => p,
                    };
                    let p = match max {
                        Some(max) => p.max(max),
                        None => p,
                    };
                    let p = match week_starts_on {
                        Some(week_starts_on) => p.weekStartsOn(week_starts_on),
                        None => p,
                    };
                    let p = match is_date_disabled {
                        Some(test) => p.isDateDisabled(move |date| test(date)),
                        None => p,
                    };
                    let p = match on_month_change {
                        Some(on_month_change) => p.onMonthChange(move |month| on_month_change.call(month)),
                        None => p,
                    };
                    p.onValueChange(move |date| {
                        if let Some(on_value_change) = &on_value_change {
                            on_value_change.call(date);
                        }
                        ask(false);
                    })
                    .style(POPUP.clone())
                })
            }))
        };
        root.children((trigger, follow(open.zip(disabled), calendar)));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn picking_a_day_sets_the_value_and_closes() {
        let mut view = Headless::new(
            || {
                let open = signal(false);
                let value = signal(None::<String>);
                view! {
                    <DatePicker id="picker" open={open} month="2024-03" value={Prop::maybe(move || value.get())}
                        onOpenChange={move |next| open.set(next)} onValueChange={move |date: String| value.set(Some(date))} />
                }
            },
            None,
        );
        let picker = |view: &mut Headless| view.document()["root"]["children"][0].clone();
        assert_eq!(picker(&mut view)["children"][0]["text"], "Pick a date");
        assert_eq!(picker(&mut view)["children"].as_array().map(Vec::len), Some(1));
        view.fire(&[0, 0], "onClick", &[]).unwrap();
        let shown = picker(&mut view);
        assert_eq!(shown["children"][1]["id"], "picker-calendar");
        // 2024-03-05, a Tuesday, in the first week from Sunday (2024-03-01 is a Friday).
        let fifth = &shown["children"][1]["children"][1]["children"][1]["children"][1]["children"][2];
        assert_eq!(fifth["id"], "picker-calendar-day-2024-03-05");
        view.fire(&[0, 1, 1, 1, 1, 2], "onClick", &[]).unwrap();
        let closed = picker(&mut view);
        assert_eq!(closed["children"].as_array().map(Vec::len), Some(1));
        assert_eq!(closed["children"][0]["text"], "March 5, 2024");
    }

    #[test]
    fn a_press_outside_closes_it() {
        let mut view = Headless::new(
            || {
                let open = signal(true);
                view! { <DatePicker id="picker" open={open} month="2024-03" formatValue={|date: String| date} onOpenChange={move |next| open.set(next)} /> }
            },
            None,
        );
        view.fire(&[0, 1], "onOutsideClick", &[]).unwrap();
        assert_eq!(view.document()["root"]["children"][0]["children"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        let text = |text: &str| String::from(text);
        assert_follows(false, true, |open| view! { <DatePicker id="dp" open={open} month="2024-03" /> });
        assert_follows(text("2024-03"), text("2024-04"), |month| view! { <DatePicker id="dp" open={true} month={month} /> });
        assert_follows(None, Some(text("2024-03-05")), |value: Prop<Option<String>>| {
            view! { <DatePicker id="dp" open={true} month="2024-03" value={Prop::maybe(move || value.get())} /> }
        });
        assert_follows(text("2024-03-04"), text("2024-03-05"), |value| view! { <DatePicker id="dp" open={true} month="2024-03" value={value} /> });
        assert_follows(text("Pick"), text("Choose"), |placeholder| view! { <DatePicker id="dp" month="2024-03" placeholder={placeholder} /> });
        assert_follows(text("2024-03-01"), text("2024-03-05"), |min| view! { <DatePicker id="dp" open={true} month="2024-03" min={min} /> });
        assert_follows(text("2024-03-28"), text("2024-03-05"), |max| view! { <DatePicker id="dp" open={true} month="2024-03" max={max} /> });
        assert_follows(0, 1, |day| view! { <DatePicker id="dp" open={true} month="2024-03" weekStartsOn={day} /> });
        assert_follows(false, true, |disabled| view! { <DatePicker id="dp" open={true} month="2024-03" disabled={disabled} /> });
    }
}
