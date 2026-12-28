//! `<Questionnaire questions values current previousLabel nextLabel submitLabel onCurrentChange
//! onValueChange onSubmit>` (packages/core/src/advanced-controls.ts): the question at `current` in a
//! Field (a text Input, a RadioGroup or a Checkbox per option), its place over it and the previous
//! and next (on the last question, submit) buttons under it. The app holds `values` and `current`.
//! A new question builds the Field again; a new answer only sets its control and the next button.
use super::checkbox::prop_text;
use super::part_ids::{Part, own_part, part_ids};
use super::radio_group::RadioOption;
use super::resizable::memo;
use super::{Button, Checkbox, Column, Field, Input, RadioGroup, Row, Text};
use crate::dom::kind::Kind;
use crate::dom::Node;
use crate::elements::{ElementProps, tag};
use crate::object::{FromMap, ObjectMap, OptionsInfo};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey};
use crate::surface::{PropInfo, props};
use crate::view::follow;
use std::rc::Rc;
use std::sync::LazyLock;

crate::options! {
    /// A question of a Questionnaire (`{ id: "name", title: "Name", type: "text" }`): `type` is
    /// `text`, `single` or `multiple`, the last two choosing among `options`.
    #[derive(Clone, Debug, PartialEq)]
    pub struct QuestionnaireQuestion {
        pub id: String,
        pub title: String,
        pub description: Option<String>,
        pub r#type: String,
        pub options: Vec<RadioOption> => RadioOption,
        pub required: bool,
        pub placeholder: Option<String>,
    }
}

/// An answer: a text question's or a single choice's text, a multiple choice's values.
#[derive(Clone, Debug, PartialEq)]
pub enum QuestionnaireAnswer {
    Text(String),
    Choices(Vec<String>),
}

impl From<&str> for QuestionnaireAnswer {
    fn from(text: &str) -> Self {
        Self::Text(text.to_string())
    }
}

impl From<String> for QuestionnaireAnswer {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<Vec<String>> for QuestionnaireAnswer {
    fn from(values: Vec<String>) -> Self {
        Self::Choices(values)
    }
}

impl<const N: usize> From<[&str; N]> for QuestionnaireAnswer {
    fn from(values: [&str; N]) -> Self {
        Self::Choices(values.iter().map(|value| value.to_string()).collect())
    }
}

/// The answers by question id (TSX `Record<string, QuestionnaireAnswer>`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuestionnaireValues(pub Vec<(String, QuestionnaireAnswer)>);

impl QuestionnaireValues {
    pub fn new() -> Self {
        Self::default()
    }

    /// Question `id`'s answer is `answer`.
    pub fn with(mut self, id: impl Into<String>, answer: impl Into<QuestionnaireAnswer>) -> Self {
        let (id, answer) = (id.into(), answer.into());
        match self.0.iter_mut().find(|(known, _)| *known == id) {
            Some((_, known)) => *known = answer,
            None => self.0.push((id, answer)),
        }
        self
    }

    pub fn get(&self, id: &str) -> Option<&QuestionnaireAnswer> {
        self.0.iter().find(|(known, _)| known == id).map(|(_, answer)| answer)
    }

    /// `{ ...base }`.
    pub fn spread(self, base: Self) -> Self {
        base
    }
}

impl IntoProp<Prop<QuestionnaireValues>> for QuestionnaireValues {
    fn into_prop(self) -> Prop<QuestionnaireValues> {
        Prop::Static(self)
    }
}

impl crate::props::StandIn for QuestionnaireValues {
    fn stand_in() -> Self {
        Self::default()
    }
}

impl FromMap for QuestionnaireValues {
    type Map = ObjectMap<QuestionnaireAnswer>;
    fn from_map(map: Self::Map) -> Self {
        Self(FromMap::from_map(map))
    }
}

impl IntoProp<QuestionnaireAnswer> for &str {
    fn into_prop(self) -> QuestionnaireAnswer {
        self.into()
    }
}

impl IntoProp<QuestionnaireAnswer> for String {
    fn into_prop(self) -> QuestionnaireAnswer {
        self.into()
    }
}

impl IntoProp<QuestionnaireAnswer> for Vec<String> {
    fn into_prop(self) -> QuestionnaireAnswer {
        self.into()
    }
}

impl<const N: usize> IntoProp<QuestionnaireAnswer> for [&str; N] {
    fn into_prop(self) -> QuestionnaireAnswer {
        self.into()
    }
}

impl OptionsInfo for QuestionnaireValues {
    const MEMBERS: &'static [PropInfo] = &[];
}

type ValueChange = Rc<dyn Fn(String, QuestionnaireAnswer)>;

/// What a Questionnaire's builder holds beside its element.
#[derive(Default)]
pub struct QuestionnaireState {
    questions: Option<Prop<Vec<QuestionnaireQuestion>>>,
    values: Option<Prop<QuestionnaireValues>>,
    current: Option<Prop<f64>>,
    previous_label: Option<Prop<String>>,
    next_label: Option<Prop<String>>,
    submit_label: Option<Prop<String>>,
    on_current_change: Option<Callback<f64>>,
    on_value_change: Option<ValueChange>,
    on_submit: Option<Rc<dyn Fn()>>,
}

static LOOK: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Direction, "column").with(StyleKey::Gap, 16).with(StyleKey::Width, "100%"));

tag!(QuestionnaireTag, "Questionnaire", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Questionnaire", "column") }, [OWN], state = QuestionnaireState);

pub type QuestionnaireProps = ElementProps<QuestionnaireTag>;

props! {
    impl ElementProps<QuestionnaireTag> => OWN {
        /// The questions (`[{ id, title, description, type, options, required, placeholder }]`),
        /// their ids unique.
        {list: QuestionnaireQuestion}
        pub fn questions(mut self, questions: impl IntoProp<Prop<Vec<QuestionnaireQuestion>>>) -> Self {
            self.state.questions = Some(questions.into_prop());
            self
        }

        /// The answers by question id.
        {object: QuestionnaireValues}
        pub fn values(mut self, values: impl IntoProp<Prop<QuestionnaireValues>>) -> Self {
            self.state.values = Some(values.into_prop());
            self
        }

        /// The index of the question shown.
        pub fn current(mut self, current: impl IntoProp<Prop<f64>>) -> Self {
            self.state.current = Some(current.into_prop());
            self
        }

        /// The previous button's label ("Previous").
        pub fn previousLabel(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.previous_label = Some(label.into_prop());
            self
        }

        /// The next button's label ("Next").
        pub fn nextLabel(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.next_label = Some(label.into_prop());
            self
        }

        /// The last question's button's label ("Submit").
        pub fn submitLabel(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.submit_label = Some(label.into_prop());
            self
        }

        /// Previous or next asks for a question: its index.
        pub fn onCurrentChange(mut self, f: impl Fn(f64) + 'static) -> Self {
            self.state.on_current_change = Some(Callback::new(f));
            self
        }

        /// The control of the question shown asks for an answer: the question's id and the answer.
        pub fn onValueChange(mut self, f: impl Fn(String, QuestionnaireAnswer) + 'static) -> Self {
            self.state.on_value_change = Some(Rc::new(f));
            self
        }

        /// Submit on the last question.
        pub fn onSubmit(mut self, f: impl Fn() + 'static) -> Self {
            self.state.on_submit = Some(Rc::new(f));
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// TSX's checks: a question to show, unique ids, options where they are chosen from, answers of
/// the question's kind.
fn validate(questions: &[QuestionnaireQuestion], values: &QuestionnaireValues, current: f64) -> usize {
    assert!(!questions.is_empty(), "tarve: Questionnaire requires at least one question");
    assert!(
        current.fract() == 0.0 && current >= 0.0 && (current as usize) < questions.len(),
        "tarve: Questionnaire current must reference a question"
    );
    let unique = |values: &mut Vec<&str>| {
        let count = values.len();
        values.sort_unstable();
        values.dedup();
        values.len() == count
    };
    assert!(unique(&mut questions.iter().map(|question| question.id.as_str()).collect()), "tarve: Questionnaire question ids must be unique");
    for question in questions {
        let id = &question.id;
        let chooses = question.r#type == "single" || question.r#type == "multiple";
        assert!(!chooses || !question.options.is_empty(), "tarve: Questionnaire question {id} requires options");
        let options: Vec<&str> = question.options.iter().map(|option| option.value.as_str()).collect();
        assert!(unique(&mut options.clone()), "tarve: Questionnaire question {id} option values must be unique");
        match (question.r#type.as_str(), values.get(id)) {
            (_, None) => {}
            ("text", Some(answer)) => assert!(matches!(answer, QuestionnaireAnswer::Text(_)), "tarve: Questionnaire answer {id} must be a string"),
            ("single", Some(answer)) => assert!(
                matches!(answer, QuestionnaireAnswer::Text(text) if text.is_empty() || options.contains(&text.as_str())),
                "tarve: Questionnaire answer {id} must reference an option"
            ),
            (_, Some(answer)) => assert!(
                matches!(answer, QuestionnaireAnswer::Choices(chosen)
                    if unique(&mut chosen.iter().map(String::as_str).collect()) && chosen.iter().all(|value| options.contains(&value.as_str()))),
                "tarve: Questionnaire answer {id} must contain unique option values"
            ),
        }
    }
    current as usize
}

fn has_answer(question: &QuestionnaireQuestion, answer: Option<&QuestionnaireAnswer>) -> bool {
    match (question.r#type.as_str(), answer) {
        ("text", Some(QuestionnaireAnswer::Text(text))) => !text.trim().is_empty(),
        ("single", Some(QuestionnaireAnswer::Text(text))) => question.options.iter().any(|option| option.value == *text),
        ("multiple", Some(QuestionnaireAnswer::Choices(chosen))) => !chosen.is_empty(),
        _ => false,
    }
}

fn with_id<T: crate::elements::Tag>(p: ElementProps<T>, id: Option<Prop<String>>) -> ElementProps<T> {
    match id {
        Some(id) => p.id(id),
        None => p,
    }
}

#[allow(non_snake_case)]
pub fn Questionnaire(props: QuestionnaireProps) -> Node {
    props.render(|root, state| {
        let QuestionnaireState { questions, values, current, previous_label, next_label, submit_label, on_current_change, on_value_change, on_submit } =
            state;
        let part: Part = Rc::new(part_ids(&root));
        let questions = memo(Prop::given_or(questions, Vec::new()));
        let values = memo(Prop::given_or(values, QuestionnaireValues::default()));
        let current = Prop::given_or(current, f64::NAN);
        let at = memo(questions.clone().zip(values.clone()).zip(current).map(|((questions, values), current)| validate(&questions, &values, current)));
        let count = memo(questions.clone().map(|questions| questions.len()));
        let place = memo(at.clone().zip(count.clone()));
        let question = memo(questions.zip(at.clone()).map(|(questions, at)| questions[at].clone()));
        let answer = memo(question.clone().zip(values).map(|(question, values)| values.get(&question.id).cloned()));
        let can_continue = memo(question.clone().zip(answer.clone()).map(|(question, answer)| !question.required || has_answer(&question, answer.as_ref())));
        let last = memo(place.clone().map(|(at, count)| at + 1 == count));

        let muted = |text: Prop<String>| create(Text, move |p| p.size(12).color("var(--muted-foreground)").children(move || prop_text(text)));
        let progress = {
            let step = muted(place.clone().map(|(at, count)| format!("{} / {count}", at + 1)));
            let percent = muted(place.map(|(at, count)| format!("{}%", ((at + 1) as f64 / count as f64 * 100.0 + 0.5).floor())));
            create(Row, move |p| p.justify("between").children(move || (step, percent)))
        };

        let field = {
            let (answer, on_value_change, part) = (answer.clone(), on_value_change.clone(), part.clone());
            follow(question, move |question| untrack(|| field(question, &answer, &on_value_change, &part)))
        };

        let previous = {
            let (at, change) = (at.clone(), on_current_change.clone());
            let label = Prop::given_or(previous_label, "Previous".to_string());
            let disabled = at.clone().map(|at| at == 0);
            let id = part("previous");
            create(Button, move |p| {
                with_id(p, id)
                    .variant("outline")
                    .disabled(disabled)
                    .onClick(move |_| {
                        if let Some(change) = &change {
                            change.call(untrack(|| at.get()) as f64 - 1.0);
                        }
                    })
                    .children(move || prop_text(label))
            })
        };
        // One button, Next and on the last question Submit: its label, id and press follow the step,
        // so it keeps its node (and the focus) as TSX's keeps its element.
        let next = {
            let next_label = Prop::given_or(next_label, "Next".to_string());
            let submit_label = Prop::given_or(submit_label, "Submit".to_string());
            let label = last.clone().zip(submit_label).zip(next_label).map(|((last, submit), next)| if last { submit } else { next });
            let id = part("next").zip(part("submit")).map(|(next, submit)| {
                if !last.is_dynamic() && !next.is_dynamic() {
                    return if last.get() { submit } else { next };
                }
                let last = last.clone();
                Prop::maybe(move || if last.get() { submit.present() } else { next.present() })
            });
            let disabled = can_continue.map(|can| !can);
            create(Button, move |p| {
                with_id(p, id)
                    .disabled(disabled)
                    .onClick(move |_| match (untrack(|| last.get()), &on_submit, &on_current_change) {
                        (true, Some(submit), _) => submit(),
                        (false, _, Some(change)) => change.call(untrack(|| at.get()) as f64 + 1.0),
                        _ => {}
                    })
                    .children(move || prop_text(label))
            })
        };
        let buttons = create(Row, move |p| p.justify("between").children(move || (previous, next)));
        root.children((progress, field, buttons));
        root.into_node()
    })
}

/// The Field of `question`, its control following `answer`.
fn field(question: QuestionnaireQuestion, answer: &Prop<Option<QuestionnaireAnswer>>, on_value_change: &Option<ValueChange>, part: &Part) -> Node {
    let QuestionnaireQuestion { id: question_id, title, description, r#type, options, required, placeholder } = question;
    let ask = {
        let (on_value_change, question_id) = (on_value_change.clone(), question_id.clone());
        Rc::new(move |answer: QuestionnaireAnswer| {
            if let Some(on_value_change) = &on_value_change {
                on_value_change(question_id.clone(), answer);
            }
        })
    };
    let text = answer.clone().map(|answer| match answer {
        Some(QuestionnaireAnswer::Text(text)) => text,
        _ => String::new(),
    });
    let control = match r#type.as_str() {
        "text" => {
            let id = own_part(part, "input", &question_id);
            create(Input, move |p| {
                let p = with_id(p, id).value(text);
                let p = match placeholder {
                    Some(placeholder) => p.placeholder(placeholder),
                    None => p,
                };
                p.onChange(move |value| ask(QuestionnaireAnswer::Text(value)))
            })
        }
        "single" => {
            let id = own_part(part, "single", &question_id);
            create(RadioGroup, move |p| with_id(p, id).value(text).options(options).onValueChange(move |value| ask(QuestionnaireAnswer::Text(value))))
        }
        _ => {
            let chosen = answer.clone().map(|answer| match answer {
                Some(QuestionnaireAnswer::Choices(chosen)) => chosen,
                _ => Vec::new(),
            });
            let boxes: Vec<Node> = options
                .into_iter()
                .map(|option| {
                    let id = own_part(part, "multiple", format!("{question_id}-{}", option.value));
                    let (chosen, ask) = (chosen.clone(), ask.clone());
                    let value = option.value;
                    let checked = {
                        let value = value.clone();
                        memo(chosen.clone().map(move |chosen| chosen.contains(&value)))
                    };
                    create(Checkbox, move |p| {
                        let p = with_id(p, id).checked(checked).label(option.label);
                        let p = if option.disabled { p.disabled(true) } else { p };
                        p.onCheckedChange(move |checked| {
                            let mut next = untrack(|| chosen.get());
                            next.retain(|known| *known != value);
                            if checked {
                                next.push(value.clone());
                            }
                            ask(QuestionnaireAnswer::Choices(next));
                        })
                    })
                })
                .collect();
            create(Column, move |p| p.gap(6).children(move || boxes))
        }
    };
    let id = own_part(part, "field", &question_id);
    create(Field, move |p| {
        let p = with_id(p, id).label(title);
        let p = match description {
            Some(description) => p.description(description),
            None => p,
        };
        let p = if required { p.required(true) } else { p };
        p.children(move || control)
    })
}

#[cfg(test)]
mod tests {
    use super::{QuestionnaireAnswer, QuestionnaireValues};
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::{Click, Event, TextValue};

    fn questions() -> Vec<super::QuestionnaireQuestion> {
        let option = |value: &str, label: &str| super::RadioOption { value: value.into(), label: label.into(), ..Default::default() };
        vec![
            super::QuestionnaireQuestion { id: "name".into(), title: "Name".into(), r#type: "text".into(), required: true, ..Default::default() },
            super::QuestionnaireQuestion {
                id: "color".into(),
                title: "Colors".into(),
                description: Some("Pick".into()),
                r#type: "multiple".into(),
                options: vec![option("red", "Red"), option("blue", "Blue")],
                ..Default::default()
            },
        ]
    }

    #[test]
    fn answering_moves_on_and_submits() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = heard.clone();
        let mut app = Headless::new(
            move || {
                let (values, current) = (signal(QuestionnaireValues::new()), signal(0.0));
                let (log, done) = (log.clone(), log.clone());
                view! {
                    <Questionnaire id="q" questions={questions()} values={values} current={current}
                        onCurrentChange={move |next| current.set(next)}
                        onValueChange={move |id: String, answer: QuestionnaireAnswer| {
                            log.borrow_mut().push(format!("{id}={answer:?}"));
                            values.update(|values| *values = values.clone().with(id, answer));
                        }}
                        onSubmit={move || done.borrow_mut().push("submit".to_string())} />
                }
            },
            None,
        );
        assert!(app.node("q-next").unwrap().disabled, "a required question waits for its answer");
        assert!(app.node("q-previous").unwrap().disabled);
        assert_eq!(app.node("q-field-name").unwrap().extra().control.clone().unwrap().label, "Name");
        app.send(Event::Change(TextValue { id: "q-input-name".into(), value: "Ann".into(), edits: None }), false);
        app.advance(std::time::Duration::ZERO);
        assert!(!app.node("q-next").unwrap().disabled);
        app.send(Event::Click(Click::of("q-next")), false);
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("q-input-name").is_none());
        assert!(app.node("q-next").is_none());
        assert!(!app.node("q-submit").unwrap().disabled, "an optional question goes on unanswered");
        app.send(Event::Click(Click::of("q-multiple-color-red")), false);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("q-multiple-color-red").unwrap().extra().control.clone().unwrap().checked, Some(true));
        assert_eq!(app.node("q-multiple-color-blue").unwrap().extra().control.clone().unwrap().checked, Some(false));
        app.send(Event::Click(Click::of("q-submit")), false);
        let heard = heard.borrow();
        assert_eq!(heard.first().map(String::as_str), Some("name=Text(\"Ann\")"));
        assert!(heard.iter().any(|line| line.starts_with("color=Choices(") && line.contains("\"red\"")), "{heard:?}");
        assert_eq!(heard.last().map(String::as_str), Some("submit"));
    }

    #[test]
    fn a_new_answer_sets_only_its_control_and_the_next_button() {
        let slot = Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let values = signal(QuestionnaireValues::new());
                handle.set(Some(values));
                view! { <Questionnaire id="q" questions={questions()} values={values} current={0} /> }
            },
            None,
        );
        let values = slot.get().unwrap();
        app.commands();
        values.set(QuestionnaireValues::new().with("name", "Ann"));
        app.advance(std::time::Duration::ZERO);
        let field = app.node("q-field-name").unwrap();
        assert_eq!(field.children.len(), 2, "the label and the input, not built again");
        super::super::resizable::tests::same_as_fresh(app, &["q", "q-field-name", "q-input-name", "q-next", "q-previous"], || {
            view! { <Questionnaire id="q" questions={questions()} values={QuestionnaireValues::new().with("name", "Ann")} current={0} /> }
        });
    }

    #[test]
    fn current_and_labels_follow_their_signals() {
        let slot = Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let (current, previous, submit) = (signal(0.0), signal("Previous".to_string()), signal("Submit".to_string()));
                handle.set(Some((current, previous, submit)));
                view! { <Questionnaire id="q" questions={questions()} values={QuestionnaireValues::new()} current={current} previousLabel={previous} submitLabel={submit} /> }
            },
            None,
        );
        let (current, previous, submit) = slot.get().unwrap();
        current.set(1.0);
        previous.set("Back".to_string());
        submit.set("Done".to_string());
        app.advance(std::time::Duration::ZERO);
        super::super::resizable::tests::same_as_fresh(app, &["q", "q-field-color", "q-multiple-color-red", "q-previous", "q-submit"], || {
            view! { <Questionnaire id="q" questions={questions()} values={QuestionnaireValues::new()} current={1} previousLabel="Back" submitLabel="Done" /> }
        });
    }

    /// Next becomes Submit on the last question: the same button (its node, so the focus stays),
    /// its label and press following the step.
    #[test]
    fn next_turns_into_submit_on_the_last_question() {
        let q = |id: &str| super::QuestionnaireQuestion { id: id.into(), title: id.into(), r#type: "text".into(), ..Default::default() };
        let submitted = Rc::new(std::cell::Cell::new(0));
        let count = submitted.clone();
        let current = signal(0.0);
        let mut app = Headless::new(
            move || {
                let count = count.clone();
                view! { <Questionnaire questions={vec![q("a"), q("b"), q("c")]} values={QuestionnaireValues::new()} current={current} onCurrentChange={move |next| current.set(next)} onSubmit={move || count.set(count.get() + 1)} /> }
            },
            None,
        );
        let button = |app: &mut Headless| (app.id_at(&[0, 2, 1]).unwrap(), app.document()["root"]["children"][0]["children"][2]["children"][1].to_string());
        let (first, shown) = button(&mut app);
        assert!(shown.contains("\"Next\""), "{shown}");
        for step in 1..=2 {
            app.fire(&[0, 2, 1], "onClick", &[]).unwrap();
            app.advance(std::time::Duration::ZERO);
            assert_eq!(current.get_untracked(), f64::from(step));
            let (id, shown) = button(&mut app);
            assert_eq!(id, first, "the same button");
            assert!(shown.contains(if step == 2 { "\"Submit\"" } else { "\"Next\"" }), "{shown}");
        }
        app.fire(&[0, 2, 1], "onClick", &[]).unwrap();
        assert_eq!((submitted.get(), current.get_untracked()), (1, 2.0));
    }

    #[test]
    #[should_panic(expected = "Questionnaire current must reference a question")]
    fn a_current_past_the_end_is_refused() {
        let _app = Headless::new(|| view! { <Questionnaire questions={questions()} values={QuestionnaireValues::new()} current={2} /> }, None);
    }
}
