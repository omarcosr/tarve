//! `<Calendar month value min max weekStartsOn disabled isDateDisabled onValueChange onMonthChange
//! rangeStart rangeEnd autoFocus>` (packages/core/src/extra-controls.ts): a month's grid of days
//! under its name and the buttons to the months either side. A press on a day picks it; the arrows,
//! Home/End and Page Up/Down move the focus through the days (WAI-ARIA's date grid), into the next
//! month too. The app holds `month` and `value`.
//!
//! Dates are `YYYY-MM-DD` and months `YYYY-MM` of the proleptic Gregorian calendar, worked out as
//! JavaScript's `Date.UTC` does (years 0 to 99 are 1900 to 1999 to it, so they are no valid date);
//! names are English, as in TSX. A change of `month` or `weekStartsOn` builds the days again; a
//! change of `value`, `min`, `max` or the range restyles only the days it changes.
use super::checkbox::prop_text;
use super::part_ids::PartIds;
use super::sheet::{app_id, part, with_id};
use super::{Button, Column, Pressable, Row, Text, View};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, El, Node};
use crate::elements::attrs::take_disabled;
use crate::elements::{AriaOptions, ControlProps, ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, computed, untrack};
use crate::style::{ButtonVariant, Style, StyleKey, button_variant, tokens};
use crate::surface::props;
use crate::view::dynamic;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_native::host::Command;
use tarve_style::theme::ThemeColor;

pub(crate) const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];

/// Days since 1970-01-01 of a proleptic Gregorian date (month 1 to 12).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let shifted = (month + 9) % 12;
    let of_year = (153 * shifted + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_cycle - 719_468
}

/// The date `days` after 1970-01-01: year, month (1 to 12), day.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_cycle = days - era * 146_097;
    let of_era = (of_cycle - of_cycle / 1460 + of_cycle / 36_524 - of_cycle / 146_096) / 365;
    let of_year = of_cycle - (365 * of_era + of_era / 4 - of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    (of_era + era * 400 + i64::from(month <= 2), month, day)
}

/// JavaScript's `Date.UTC(year, month_index, day)` in days: months and days past their range carry
/// over, and years 0 to 99 are 1900 to 1999.
fn utc(year: i64, month_index: i64, day: i64) -> i64 {
    let year = if (0..=99).contains(&year) { year + 1900 } else { year };
    days_from_civil(year + month_index.div_euclid(12), month_index.rem_euclid(12) + 1, 1) + day - 1
}

/// 0 for Sunday to 6 for Saturday.
fn weekday(days: i64) -> i64 {
    (days + 4).rem_euclid(7)
}

/// A date of the calendar, `serial` its day number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ParsedDate {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub serial: i64,
}

fn digits(text: &str) -> Option<i64> {
    text.bytes().all(|byte| byte.is_ascii_digit()).then(|| text.parse().ok()).flatten()
}

/// `YYYY-MM-DD`, a date that exists (extra-controls.ts `parseCalendarDate`).
pub(crate) fn parse_date(value: &str, label: &str) -> ParsedDate {
    let parts = (value.len() == 10 && value.as_bytes()[4] == b'-' && value.as_bytes()[7] == b'-')
        .then(|| Some((digits(&value[..4])?, digits(&value[5..7])?, digits(&value[8..])?)))
        .flatten();
    let Some((year, month, day)) = parts else {
        panic!("{label} must use YYYY-MM-DD");
    };
    let serial = utc(year, month - 1, day);
    assert!(civil_from_days(serial) == (year, month, day), "{label} must be a valid calendar date");
    ParsedDate { year, month, day, serial }
}

/// `YYYY-MM` (extra-controls.ts `parseCalendarMonth`): year and month.
pub(crate) fn parse_month(value: &str) -> (i64, i64) {
    let parts = (value.len() == 7 && value.as_bytes()[4] == b'-').then(|| Some((digits(&value[..4])?, digits(&value[5..])?))).flatten();
    let Some((year, month)) = parts else {
        panic!("Calendar month must use YYYY-MM");
    };
    assert!((1..=12).contains(&month), "Calendar month must be between 01 and 12");
    (year, month)
}

fn date_string(year: i64, month: i64, day: i64) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

fn serial_date(serial: i64) -> String {
    let (year, month, day) = civil_from_days(serial);
    date_string(year, month, day)
}

/// The month `amount` months from `value`.
fn move_month(value: &str, amount: i64) -> String {
    let (year, month) = parse_month(value);
    let (year, month, _) = civil_from_days(utc(year, month - 1 + amount, 1));
    format!("{year:04}-{month:02}")
}

/// `February 2024`.
fn month_label(month: &str) -> String {
    let (year, month) = parse_month(month);
    format!("{} {year}", MONTHS[month as usize - 1])
}

/// A value given (`None` while it is left out); an empty one is a value, checked as TSX checks it.
fn given(value: &Option<Prop<String>>) -> Option<String> {
    value.as_ref().and_then(Prop::present)
}

/// What a calendar's props say, checked (extra-controls.ts `validateCalendarInputs`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Inputs {
    pub month: String,
    pub value: Option<String>,
    pub selected: Option<ParsedDate>,
    pub minimum: Option<ParsedDate>,
    pub maximum: Option<ParsedDate>,
    pub week_starts_on: i64,
    /// The range shown, ends included.
    pub range: Option<(i64, i64)>,
    pub range_start: Option<String>,
    pub range_end: Option<String>,
}

impl Inputs {
    pub(crate) fn new(month: String, value: Option<String>, min: Option<String>, max: Option<String>, week_starts_on: i64) -> Self {
        parse_month(&month);
        assert!((0..=6).contains(&week_starts_on), "Calendar weekStartsOn must be between 0 and 6");
        let selected = value.as_deref().map(|value| parse_date(value, "Calendar value"));
        let minimum = min.as_deref().map(|min| parse_date(min, "Calendar min"));
        let maximum = max.as_deref().map(|max| parse_date(max, "Calendar max"));
        if let (Some(minimum), Some(maximum)) = (minimum, maximum) {
            assert!(minimum.serial <= maximum.serial, "Calendar min must be before or equal to max");
        }
        if let (Some(selected), Some(minimum)) = (selected, minimum) {
            assert!(selected.serial >= minimum.serial, "Calendar value must be on or after min");
        }
        if let (Some(selected), Some(maximum)) = (selected, maximum) {
            assert!(selected.serial <= maximum.serial, "Calendar value must be on or before max");
        }
        Self { month, value, selected, minimum, maximum, week_starts_on, range: None, range_start: None, range_end: None }
    }

    /// With the range from `start` to `end` (`start` alone: its day).
    fn with_range(mut self, start: Option<String>, end: Option<String>) -> Self {
        if let Some(start_text) = &start {
            let from = parse_date(start_text, "Calendar rangeStart").serial;
            let to = end.as_deref().map_or(from, |end| parse_date(end, "Calendar rangeEnd").serial);
            assert!(to >= from, "Calendar rangeStart must be before or equal to rangeEnd");
            self.range = Some((from, to));
        }
        self.range_start = start;
        self.range_end = end;
        self
    }

    /// A day no one may pick: the calendar is disabled, it is out of `min`/`max`, or rejected.
    fn blocked(&self, date: &str, serial: i64, disabled: bool, is_disabled: Option<&DateTest>) -> bool {
        disabled
            || self.minimum.is_some_and(|minimum| serial < minimum.serial)
            || self.maximum.is_some_and(|maximum| serial > maximum.serial)
            || is_disabled.is_some_and(|test| test(date.to_string()))
    }
}

type DateTest = Rc<dyn Fn(String) -> bool>;

/// The date a key moves a date grid's focus to (extra-controls.ts `calendarKeyTarget`): a day or a
/// week either way, the start or end of the week, the same day a month either way (the month's last
/// when it is shorter); within `min`/`max`, past days `is_disabled` rejects, a year of tries at most.
fn key_target(from: ParsedDate, key: &str, inputs: &Inputs, is_disabled: Option<&DateTest>) -> Option<String> {
    let week_start = from.serial - (weekday(from.serial) - inputs.week_starts_on + 7) % 7;
    let months = match key {
        "PageUp" => -1,
        "PageDown" => 1,
        _ => 0,
    };
    let step = |attempt: i64| -> Option<i64> {
        Some(match key {
            "ArrowLeft" => from.serial - attempt,
            "ArrowRight" => from.serial + attempt,
            "ArrowUp" => from.serial - attempt * 7,
            "ArrowDown" => from.serial + attempt * 7,
            "Home" => (week_start + attempt - 1).min(from.serial),
            "End" => (week_start + 7 - attempt).max(from.serial),
            "PageUp" | "PageDown" => {
                let (_, _, length) = civil_from_days(utc(from.year, from.month + months * attempt, 0));
                utc(from.year, from.month - 1 + months * attempt, from.day.min(length))
            }
            _ => return None,
        })
    };
    let mut previous = from.serial;
    for attempt in 1..=366 {
        let mut serial = step(attempt)?;
        if let Some(maximum) = inputs.maximum {
            serial = serial.min(maximum.serial);
        }
        if let Some(minimum) = inputs.minimum {
            serial = serial.max(minimum.serial);
        }
        if serial == from.serial {
            return None;
        }
        // Held at min/max: that date was already rejected.
        if serial == previous {
            continue;
        }
        let date = serial_date(serial);
        if !is_disabled.is_some_and(|test| test(date.clone())) {
            return Some(date);
        }
        previous = serial;
    }
    None
}

/// What a Calendar's builder holds beside its element.
#[derive(Default)]
pub struct CalendarState {
    month: Option<Prop<String>>,
    value: Option<Prop<String>>,
    min: Option<Prop<String>>,
    max: Option<Prop<String>>,
    week_starts_on: Option<Prop<i32>>,
    is_date_disabled: Option<DateTest>,
    on_value_change: Option<Callback<String>>,
    on_month_change: Option<Callback<String>>,
    range_start: Option<Prop<String>>,
    range_end: Option<Prop<String>>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Direction, "column")
        .with(StyleKey::Gap, 10)
        .with(StyleKey::Width, 270)
        .with(StyleKey::Padding, 12)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_MD)
});

static STEP: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Width, 32).with(StyleKey::MinWidth, 32).with(StyleKey::Padding, 0));
static WEEK: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Display, "grid").with(StyleKey::Columns, 7).with(StyleKey::Gap, 4));
static BLANK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, 34).with(StyleKey::Height, 34));
static WEEKDAY: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, 34));
static WEEKDAY_TEXT: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, 34).with(StyleKey::TextAlign, "center"));

/// A day's look, by whether it is picked (`default`), in the range (`secondary`) or neither.
static DAYS: LazyLock<[Style; 3]> = LazyLock::new(|| {
    [ButtonVariant::Ghost, ButtonVariant::Secondary, ButtonVariant::Default].map(|variant| {
        Style::new()
            .with(StyleKey::Width, 34)
            .with(StyleKey::MinWidth, 34)
            .with(StyleKey::Height, 34)
            .with(StyleKey::Padding, 0)
            .with(StyleKey::Align, "center")
            .with(StyleKey::Justify, "center")
            .with(StyleKey::Shrink, 0)
            .overlay(&button_variant(variant))
            .with(
                StyleKey::Disabled,
                Style::new().with(StyleKey::Background, ThemeColor::Disabled).with(StyleKey::Foreground, ThemeColor::DisabledForeground),
            )
    })
});

tag!(
    CalendarTag,
    "Calendar",
    Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Calendar", "column") },
    [OWN],
    state = CalendarState
);

pub type CalendarProps = ElementProps<CalendarTag>;

props! {
    impl ElementProps<CalendarTag> => OWN {
        /// The month shown (`YYYY-MM`).
        pub fn month(mut self, month: impl IntoProp<Prop<String>>) -> Self {
            self.state.month = Some(month.into_prop());
            self
        }

        /// The picked date (`YYYY-MM-DD`; empty for none).
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// The first date that may be picked.
        pub fn min(mut self, min: impl IntoProp<Prop<String>>) -> Self {
            self.state.min = Some(min.into_prop());
            self
        }

        /// The last date that may be picked.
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

        /// The first day of a range shown selected (the ends as `value` is, the days between lighter).
        pub fn rangeStart(mut self, start: impl IntoProp<Prop<String>>) -> Self {
            self.state.range_start = Some(start.into_prop());
            self
        }

        /// The last day of the range (`rangeStart`'s day without it).
        pub fn rangeEnd(mut self, end: impl IntoProp<Prop<String>>) -> Self {
            self.state.range_end = Some(end.into_prop());
            self
        }

        /// It shows its month: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// Where a day stands.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DayState {
    blocked: bool,
    /// Picked, or an end of the range.
    active: bool,
    within: bool,
}

#[allow(non_snake_case)]
pub fn Calendar(props: CalendarProps) -> Node {
    props.render(|root, state| {
        let CalendarState {
            month,
            value,
            min,
            max,
            week_starts_on,
            is_date_disabled,
            on_value_change,
            on_month_change,
            range_start,
            range_end,
        } = state;
        let key = root.key();
        let id = app_id(key);
        let (text_direction, disabled) = (dom::watched(key, El::text_direction), take_disabled(key).with_default(false));
        let auto_focus = dom::watched(key, |el| el.attr("autoFocus").is_some_and(AttrValue::as_bool));
        let month = Prop::given_or(month, String::new());
        let reactive = [&value, &min, &max, &range_start, &range_end].into_iter().any(|prop| prop.as_ref().is_some_and(Prop::is_dynamic))
            || month.is_dynamic()
            || week_starts_on.as_ref().is_some_and(Prop::is_dynamic)
            || disabled.is_dynamic();
        let ranged = Prop::given(range_start.clone()).map(|start| start.is_some());
        let inputs: Computed<Rc<Inputs>> = {
            let month = month.clone();
            computed(move || {
                let week_starts_on = week_starts_on.as_ref().map_or(0, |day| day.get_or(0));
                let inputs = Inputs::new(month.get(), given(&value), given(&min), given(&max), i64::from(week_starts_on));
                Rc::new(inputs.with_range(given(&range_start), given(&range_end)))
            })
        };
        let change_month = move |next: String| {
            if let Some(on_month_change) = &on_month_change {
                on_month_change.call(next);
            }
        };
        let step = |suffix: &str, amount: i64, label: &'static str| {
            let id = part(&id, suffix);
            let change_month = change_month.clone();
            let month = month.clone();
            let disabled = disabled.clone();
            create(Button, move |p| {
                with_id(p, id)
                    .variant("ghost")
                    .size("sm")
                    .disabled(disabled)
                    .onClick(move |_| change_month(move_month(&untrack(|| month.get()), amount)))
                    .style(STEP.clone())
                    .children(|| label)
            })
        };
        let header = {
            let previous = step("previous", -1, "‹");
            let next = step("next", 1, "›");
            let id = part(&id, "label");
            let label = month.clone().map(|month| month_label(&month));
            let label = create(Text, move |p| with_id(p, id).size(14).weight(600).children(move || prop_text(label)));
            create(Row, move |p| p.align("center").justify("between").children(move || (previous, label, next)))
        };
        let shape = computed(move || inputs.with(|inputs| (inputs.month.clone(), inputs.week_starts_on)));
        let cells = Cells {
            base: id.clone(),
            inputs,
            reactive,
            disabled,
            is_date_disabled,
            on_value_change,
            change_month: Rc::new(change_month),
            text_direction,
            auto_focus,
        };
        let grid = {
            let id = part(&id, "grid");
            let control = month.map(|month| ControlProps::new("grid").label(month_label(&month)));
            let aria = ranged.map(|ranged| AriaOptions::default().multiselectable(ranged).0);
            create(Column, move |p| {
                with_id(p, id).control(control).aria(aria).gap(10).children(move || {
                    if !reactive {
                        let (month, week_starts_on) = shape.get();
                        return crate::view::View::into_node(cells.weeks(&month, week_starts_on));
                    }
                    dynamic(move || {
                        let (month, week_starts_on) = shape.get();
                        untrack(|| cells.weeks(&month, week_starts_on))
                    })
                })
            })
        };
        root.children((header, grid));
        root.into_node()
    })
}

/// What builds a month's days.
struct Cells {
    /// Names the days (TSX `id ?? componentPath()`).
    base: Rc<PartIds>,
    inputs: Computed<Rc<Inputs>>,
    /// A prop the days follow is reactive: else each is built once, as it stays.
    reactive: bool,
    disabled: Prop<bool>,
    is_date_disabled: Option<DateTest>,
    on_value_change: Option<Callback<String>>,
    change_month: Rc<dyn Fn(String)>,
    text_direction: Prop<Option<String>>,
    auto_focus: Prop<bool>,
}

impl Cells {
    /// The weekday names, then the weeks of `month`.
    fn weeks(&self, month: &str, week_starts_on: i64) -> (Node, Node) {
        let names = create(View, move |p| {
            p.control(ControlProps::new("row")).style(WEEK.clone()).children(move || {
                (0..7)
                    .map(|index| {
                        let label = WEEKDAYS[((week_starts_on + index) % 7) as usize];
                        create(View, move |p| {
                            p.control(ControlProps::new("columnheader").label(label)).style(WEEKDAY.clone()).children(move || {
                                create(Text, move |p| {
                                    p.size(11).weight(500).color("var(--muted-foreground)").style(WEEKDAY_TEXT.clone()).children(move || label)
                                })
                            })
                        })
                    })
                    .collect::<Vec<_>>()
            })
        });
        let (year, number) = parse_month(month);
        let (_, _, days) = civil_from_days(utc(year, number, 0));
        let leading = (weekday(utc(year, number - 1, 1)) - week_starts_on + 7) % 7;
        let trailing = (7 - (leading + days) % 7) % 7;
        // Keyed as TSX's: a blank keeps its node at its place among the leading or trailing ones.
        let blank = |key: String| create(View, move |p| p.key(key).control(ControlProps::new("gridcell")).style(BLANK.clone()));
        let focus = untrack(|| self.auto_focus.get()).then(|| self.focus_date(month, year, number, days)).flatten();
        let mut cells: Vec<Node> = (0..leading).map(|index| blank(format!("leading-{index}"))).collect();
        for day in 1..=days {
            let date = parse_date(&date_string(year, number, day), "Calendar date");
            cells.push(self.day(date));
        }
        cells.extend((0..trailing).map(|index| blank(format!("trailing-{index}"))));
        let mut weeks = Vec::with_capacity(cells.len() / 7);
        let mut cells = cells.into_iter();
        loop {
            let week: Vec<Node> = cells.by_ref().take(7).collect();
            if week.is_empty() {
                break;
            }
            weeks.push(create(View, move |p| p.control(ControlProps::new("row")).style(WEEK.clone()).children(move || week)));
        }
        if let Some(date) = focus {
            crate::app::send_own(Command::Focus { id: format!("{}-day-{date}", self.base.base()), prevent_scroll: false });
        }
        (names, create(Column, move |p| p.gap(4).children(move || weeks)))
    }

    /// The day `autoFocus` focuses: `value`'s, `rangeStart`'s or `rangeEnd`'s when it is of this
    /// month and may be picked, else the first that may.
    fn focus_date(&self, month: &str, year: i64, number: i64, days: i64) -> Option<String> {
        let disabled = untrack(|| self.disabled.get());
        self.inputs.with_untracked(|inputs| {
            let open = |date: &String| {
                date.get(..7) == Some(month) && !inputs.blocked(date, parse_date(date, "Calendar date").serial, disabled, self.is_date_disabled.as_ref())
            };
            [&inputs.value, &inputs.range_start, &inputs.range_end]
                .into_iter()
                .flatten()
                .find(|&date| open(date))
                .cloned()
                .or_else(|| (1..=days).map(|day| date_string(year, number, day)).find(|date| open(date)))
        })
    }

    fn day(&self, date: ParsedDate) -> Node {
        let text = date_string(date.year, date.month, date.day);
        let inputs = self.inputs;
        let read = {
            let (text, disabled, is_date_disabled) = (text.clone(), self.disabled.clone(), self.is_date_disabled.clone());
            move || {
                let disabled = disabled.get();
                inputs.with(|inputs| {
                    let within = inputs.range.is_some_and(|(start, end)| (start..=end).contains(&date.serial));
                    let end = inputs.range.is_some_and(|(start, end)| date.serial == start || date.serial == end);
                    DayState {
                        blocked: inputs.blocked(&text, date.serial, disabled, is_date_disabled.as_ref()),
                        active: inputs.selected.is_some_and(|selected| selected.serial == date.serial) || within && end,
                        within,
                    }
                })
            }
        };
        let state = if self.reactive {
            let state = computed(read);
            Prop::Dynamic(Rc::new(move || state.get()))
        } else {
            Prop::Static(read())
        };
        let pick = {
            let on_value_change = self.on_value_change.clone();
            let text = text.clone();
            move |_| {
                if let Some(on_value_change) = &on_value_change {
                    on_value_change.call(text.clone());
                }
            }
        };
        let key = {
            let (base, change_month, text_direction) = (self.base.clone(), self.change_month.clone(), self.text_direction.clone());
            let is_date_disabled = self.is_date_disabled.clone();
            move |key: String| {
                let direction = crate::state::direction(untrack(|| text_direction.get()).as_deref());
                let key = crate::state::logical_arrow(&key, direction);
                let Some(target) = inputs.with_untracked(|inputs| key_target(date, key, inputs, is_date_disabled.as_ref()).map(|target| (target, inputs.month.clone())))
                else {
                    return;
                };
                let (target, month) = target;
                if target[..7] != month {
                    change_month(target[..7].to_string());
                }
                crate::app::send_own(Command::Focus { id: format!("{}-day-{target}", base.base()), prevent_scroll: false });
            }
        };
        let id = {
            let text = text.clone();
            self.base.part(move |base| format!("{base}-day-{text}"))
        };
        let control = state.clone().map(move |DayState { active, within, .. }| ControlProps::new("gridcell").label(text.clone()).selected(active || within));
        let style = state.clone().map(|DayState { active, within, .. }| DAYS[if active { 2 } else if within { 1 } else { 0 }].clone());
        let color = state.clone().map(|DayState { blocked, active, within }| {
            match (blocked, active, within) {
                (true, ..) => "var(--disabled-foreground)",
                (_, true, _) => "var(--primary-foreground)",
                (_, _, true) => "var(--secondary-foreground)",
                _ => "var(--foreground)",
            }
            .to_string()
        });
        create(Pressable, move |p| {
            let p = p.id(id).disabled(state.map(|state| state.blocked)).control(control).onClick(pick).onKeyDown(key);
            let p = match style {
                Prop::Static(style) => p.style(style),
                Prop::Dynamic(read) => p.style(move || read()),
            };
            p.children(move || create(Text, move |p| p.size(13).weight(500).color(color).children(move || date.day)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Inputs, civil_from_days, days_from_civil, key_target, move_month, parse_date, utc, weekday};
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn dates_follow_javascripts_date_utc() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(civil_from_days(utc(2024, 2, 0)), (2024, 2, 29));
        assert_eq!(civil_from_days(utc(2023, 2, 0)), (2023, 2, 28));
        assert_eq!(civil_from_days(utc(2024, -1, 1)), (2023, 12, 1));
        assert_eq!(civil_from_days(utc(50, 0, 1)), (1950, 1, 1));
        assert_eq!(weekday(utc(2024, 1, 1)), 4);
        assert_eq!(move_month("2024-01", -1), "2023-12");
        assert_eq!(move_month("2024-12", 1), "2025-01");
    }

    #[test]
    #[should_panic(expected = "Calendar value must be a valid calendar date")]
    fn a_date_that_does_not_exist_is_refused() {
        parse_date("2023-02-29", "Calendar value");
    }

    #[test]
    #[should_panic(expected = "Calendar min must use YYYY-MM-DD")]
    fn a_date_in_another_form_is_refused() {
        parse_date("2024-2-1", "Calendar min");
    }

    #[test]
    fn keys_move_through_days_weeks_and_months() {
        let inputs = Inputs::new("2024-01".into(), None, Some("2024-01-03".into()), None, 1);
        let from = parse_date("2024-01-31", "date");
        let target = |key: &str| key_target(from, key, &inputs, None);
        assert_eq!(target("ArrowRight").as_deref(), Some("2024-02-01"));
        assert_eq!(target("ArrowUp").as_deref(), Some("2024-01-24"));
        assert_eq!(target("PageDown").as_deref(), Some("2024-02-29"));
        assert_eq!(target("Home").as_deref(), Some("2024-01-29"));
        assert_eq!(target("End").as_deref(), Some("2024-02-04"));
        let first = parse_date("2024-01-03", "date");
        assert_eq!(key_target(first, "ArrowLeft", &inputs, None), None);
        let rejected: Rc<dyn Fn(String) -> bool> = Rc::new(|date: String| date.ends_with("02"));
        let from = parse_date("2024-01-01", "date");
        let inputs = Inputs::new("2024-01".into(), None, None, None, 0);
        assert_eq!(key_target(from, "ArrowRight", &inputs, Some(&rejected)).as_deref(), Some("2024-01-03"));
    }

    #[test]
    fn a_month_lays_out_its_weeks_and_picks_a_day() {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let seen = picked.clone();
        let mut view = Headless::new(
            move || {
                let value = signal(String::from("2024-02-10"));
                let seen = seen.clone();
                view! {
                    <Calendar id="cal" month="2024-02" value={value} weekStartsOn={1}
                        onValueChange={move |date: String| { seen.borrow_mut().push(date.clone()); value.set(date) }} />
                }
            },
            None,
        );
        let document = view.document();
        let calendar = &document["root"]["children"][0];
        assert_eq!(calendar["children"][0]["children"][1]["text"], "February 2024");
        let grid = &calendar["children"][1];
        assert_eq!(grid["control"]["label"], "February 2024");
        assert_eq!(grid["children"][0]["children"][0]["control"]["label"], "Mo");
        // 2024-02-01 is a Thursday: three blank days on a week from Monday.
        let first_week = &grid["children"][1]["children"][0];
        assert_eq!(first_week["children"][3]["id"], "cal-day-2024-02-01");
        let tenth = &grid["children"][1]["children"][1]["children"][5];
        assert_eq!(tenth["id"], "cal-day-2024-02-10");
        assert_eq!(tenth["control"]["selected"], true);
        // The fifth week's first day, the 26th.
        view.fire(&[0, 1, 1, 4, 0], "onClick", &[]).unwrap();
        assert_eq!(*picked.borrow(), ["2024-02-26"]);
        let document = view.document();
        let weeks = &document["root"]["children"][0]["children"][1]["children"][1];
        assert_eq!(weeks["children"][4]["children"][0]["control"]["selected"], true);
        assert_eq!(weeks["children"][1]["children"][5]["control"]["selected"], false);
    }

    #[test]
    fn a_key_past_the_month_asks_for_the_next_one_and_focuses_its_day() {
        let months = Rc::new(RefCell::new(Vec::new()));
        let seen = months.clone();
        let mut view = Headless::new(
            move || {
                let month = signal(String::from("2024-02"));
                let seen = seen.clone();
                view! { <Calendar id="cal" month={month} onMonthChange={move |next: String| { seen.borrow_mut().push(next.clone()); month.set(next) }} /> }
            },
            None,
        );
        view.commands();
        // 2024-02-29, a Thursday, in the fifth week of a month whose weeks start on Sunday.
        view.fire(&[0, 1, 1, 4, 4], "onKeyDown", &[serde_json::json!("ArrowRight")]).unwrap();
        assert_eq!(*months.borrow(), ["2024-03"]);
        let commands = view.commands();
        assert!(
            commands.iter().any(|command| matches!(command, crate::host::Command::Focus { id, .. } if id == "cal-day-2024-03-01")),
            "{commands:?}"
        );
        assert_eq!(view.document()["root"]["children"][0]["children"][0]["children"][1]["text"], "March 2024");
    }

    #[test]
    fn focus_and_the_selected_day_survive_a_month_away_and_back() {
        use tarve_native::host::{Command, Node as NativeNode, TreeMutation};
        /// The nodes of `ids` that what `view` sent since the last call made (else they stayed).
        fn made(view: &mut Headless, ids: &[&str]) -> Vec<String> {
            fn walk(node: &NativeNode, ids: &[&str], out: &mut Vec<String>) {
                if ids.contains(&&*node.id) {
                    out.push(node.id.to_string());
                }
                node.children.iter().for_each(|child| walk(child, ids, out));
            }
            let mut out = Vec::new();
            for command in view.commands() {
                match command {
                    Command::Mutate { mutations } => mutations.iter().for_each(|mutation| {
                        if let TreeMutation::Create { node } = mutation {
                            walk(node, ids, &mut out);
                        }
                    }),
                    Command::Update { root } => walk(&root, ids, &mut out),
                    _ => {}
                }
            }
            out
        }
        let mut view = Headless::new(
            move || {
                let (month, value) = (signal(String::from("2024-02")), signal(String::from("2024-02-10")));
                view! {
                    <Calendar id="cal" month={month} value={value} onMonthChange={move |next: String| month.set(next)}
                        onValueChange={move |date: String| value.set(date)} />
                }
            },
            None,
        );
        let buttons = ["cal-previous", "cal-next"];
        let label = |view: &mut Headless| view.document()["root"]["children"][0]["children"][0]["children"][1]["text"].clone();
        // The day at `week` and `index` of the shown month (weeks from Sunday).
        let day = |view: &mut Headless, week: usize, index: usize| view.document()["root"]["children"][0]["children"][1]["children"][1]["children"][week]["children"][index].clone();
        view.commands();
        // As TSX's Buttons, the month buttons keep their nodes (and the focus a click gave them).
        view.fire(&[0, 0, 2], "onClick", &[]).unwrap();
        assert_eq!(label(&mut view), "March 2024");
        assert!(made(&mut view, &buttons).is_empty());
        view.fire(&[0, 0, 0], "onClick", &[]).unwrap();
        assert_eq!(label(&mut view), "February 2024");
        assert!(made(&mut view, &buttons).is_empty());
        // Back in its month, the value's day is selected again (2024-02-01 is a Thursday).
        let tenth = day(&mut view, 1, 6);
        assert_eq!((&tenth["id"], &tenth["control"]["selected"]), (&"cal-day-2024-02-10".into(), &true.into()));
        // The day picked keeps its node, as TSX's day keyed by its date does.
        view.fire(&[0, 1, 1, 4, 1], "onClick", &[]).unwrap();
        let picked = day(&mut view, 4, 1);
        assert_eq!((&picked["id"], &picked["control"]["selected"]), (&"cal-day-2024-02-26".into(), &true.into()));
        assert_eq!(day(&mut view, 1, 6)["control"]["selected"], false);
        assert!(made(&mut view, &["cal-day-2024-02-26", "cal-day-2024-02-10"]).is_empty());
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        use crate::style::{Style, StyleKey};
        let text = |text: &str| String::from(text);
        assert_follows(text("2024-02"), text("2024-03"), |month| view! { <Calendar id="cal" month={month} value="2024-03-05" /> });
        assert_follows(text("2024-02-10"), text("2024-02-12"), |value| view! { <Calendar id="cal" month="2024-02" value={value} /> });
        assert_follows(text("2024-02-01"), text("2024-02-12"), |min| view! { <Calendar id="cal" month="2024-02" min={min} /> });
        assert_follows(text("2024-02-28"), text("2024-02-12"), |max| view! { <Calendar id="cal" month="2024-02" max={max} /> });
        assert_follows(0, 1, |day| view! { <Calendar id="cal" month="2024-02" weekStartsOn={day} /> });
        assert_follows(text("2024-02-01"), text("2024-02-05"), |start| view! { <Calendar id="cal" month="2024-02" rangeStart={start} rangeEnd="2024-02-09" /> });
        assert_follows(text("2024-02-06"), text("2024-02-09"), |end| view! { <Calendar id="cal" month="2024-02" rangeStart="2024-02-05" rangeEnd={end} /> });
        assert_follows(false, true, |disabled| view! { <Calendar id="cal" month="2024-02" disabled={disabled} /> });
        assert_follows(text("ltr"), text("rtl"), |direction| {
            view! { <Calendar id="cal" month="2024-02" style={move || Style::new().with(StyleKey::TextDirection, direction.get())} /> }
        });
        // Left out, it selects nothing.
        assert_follows(None, Some(text("2024-02-12")), |value: Prop<Option<String>>| {
            view! { <Calendar id="cal" month="2024-02" value={Prop::maybe(move || value.get())} /> }
        });
    }

    #[test]
    #[should_panic(expected = "Calendar value must use YYYY-MM-DD")]
    fn an_empty_value_is_no_date() {
        // TSX checks `value` unless it is undefined: "" throws.
        Headless::new(|| view! { <Calendar month="2024-02" value="" /> }, None);
    }
}
