//! Drives a finished app from its command line, without touching its code (as
//! packages/core/src/app/automation.ts does):
//!
//!   app --tarve-script="click:Tasks;type:Hi;key:Enter" --tarve-snapshot=shot.png
//!
//! Steps run in order once the first frame is drawn: `click:<text>` clicks the node whose text
//! (or control label) is that text, `type:<text>` types into the focused field, `key:<name>`
//! presses a key, `hover:<text>` moves the pointer over a node, `move:<x>,<y>` moves it to a window
//! point, `down` and `up` press and release the button where the pointer is, `wheel:<px>` scrolls
//! under the pointer, `wait:<ms>` sleeps and `capture:<path>` saves a PNG mid-script. Then
//! `--tarve-snapshot` saves the final frame, `--tarve-inspect` writes the node tree as JSON and the
//! app closes (`--tarve-keep` leaves it open). TARVE_SCRIPT, TARVE_SNAPSHOT, TARVE_INSPECT and
//! TARVE_KEEP=1 do the same. The script runs on a thread of its own, sending through the window's
//! host (scripted input needs the window's `debug`, which a script turns on); a failed step ends
//! the app with an error (exit code 1).
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tarve_native::host::{Captured, Command, Host, InspectAnswer, InspectSnapshot, NodeSnapshot};

/// The request ids the script's inspects and captures go by.
const REQUEST: &str = "tarve-script:";

/// How long a step waits for what it asked native.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the script waits for the first frame.
const READY_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) struct Automation {
    steps: Vec<Step>,
    snapshot: Option<String>,
    inspect: Option<String>,
    keep: bool,
}

#[derive(Debug, PartialEq)]
enum Step {
    Click(String),
    Type(String),
    Key(String),
    Hover(String),
    Move(f64, f64),
    Down,
    Up,
    Wheel(f64),
    Wait(u64),
    Capture(String),
}

const KEYS: &[(&str, &str)] = &[
    ("enter", "Enter"),
    ("return", "Enter"),
    ("tab", "Tab"),
    ("esc", "Escape"),
    ("escape", "Escape"),
    ("space", "Space"),
    ("backspace", "Backspace"),
    ("delete", "Delete"),
    ("del", "Delete"),
    ("home", "Home"),
    ("end", "End"),
    ("pageup", "PageUp"),
    ("pagedown", "PageDown"),
    ("up", "ArrowUp"),
    ("down", "ArrowDown"),
    ("left", "ArrowLeft"),
    ("right", "ArrowRight"),
    ("arrowup", "ArrowUp"),
    ("arrowdown", "ArrowDown"),
    ("arrowleft", "ArrowLeft"),
    ("arrowright", "ArrowRight"),
    ("selectall", "SelectAll"),
];

fn parse(script: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for raw in script.split(';') {
        if raw.trim().is_empty() {
            continue;
        }
        // Only the verb is trimmed: `type: a ` keeps the spaces it types.
        let (verb, arg) = raw.split_once(':').unwrap_or((raw, ""));
        let verb = verb.trim().to_lowercase();
        let step = match verb.as_str() {
            "click" if arg.is_empty() => return Err("tarve-script: click needs a text".into()),
            "click" => Step::Click(arg.to_string()),
            "type" => Step::Type(arg.to_string()),
            "hover" if arg.is_empty() => return Err("tarve-script: hover needs a text".into()),
            "hover" => Step::Hover(arg.to_string()),
            "move" => {
                let point = arg.split_once(',').and_then(|(x, y)| {
                    Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))
                });
                match point {
                    Some((x, y)) if x.is_finite() && y.is_finite() => Step::Move(x, y),
                    _ => return Err(format!("tarve-script: move needs x,y, got {arg:?}")),
                }
            }
            "down" => Step::Down,
            "up" => Step::Up,
            "wheel" => match arg.trim().parse::<f64>() {
                Ok(delta) if delta.is_finite() && delta != 0.0 => Step::Wheel(delta),
                _ => {
                    return Err(format!(
                        "tarve-script: wheel needs a non-zero pixel delta, got {arg:?}"
                    ));
                }
            },
            "key" if arg.trim().is_empty() => return Err("tarve-script: key needs a name".into()),
            "key" => {
                let name = arg.trim();
                let lower = name.to_lowercase();
                Step::Key(
                    KEYS.iter()
                        .find(|(alias, _)| *alias == lower)
                        .map_or(name, |(_, key)| key)
                        .to_string(),
                )
            }
            "wait" => match arg.trim().parse::<f64>() {
                Ok(ms) if ms.is_finite() && ms >= 0.0 => Step::Wait(ms as u64),
                _ => {
                    return Err(format!(
                        "tarve-script: wait needs milliseconds, got {arg:?}"
                    ));
                }
            },
            "capture" if arg.trim().is_empty() => {
                return Err("tarve-script: capture needs a path".into());
            }
            "capture" => Step::Capture(arg.trim().to_string()),
            _ => {
                return Err(format!(
                    "tarve-script: unknown step {verb:?} (click, hover, move, down, up, wheel, type, key, wait, capture)"
                ));
            }
        };
        steps.push(step);
    }
    Ok(steps)
}

/// `--tarve-<name>=<value>` (the last one), else the environment variable.
fn option(name: &str, variable: &str) -> Option<String> {
    let prefix = format!("--tarve-{name}=");
    let flag = std::env::args_os().rev().find_map(|arg| {
        arg.to_string_lossy()
            .strip_prefix(&prefix)
            .map(str::to_string)
    });
    flag.or_else(|| std::env::var(variable).ok())
}

/// Whether the command line or the environment asks for automation.
pub(crate) fn requested() -> bool {
    option("script", "TARVE_SCRIPT").is_some()
        || option("snapshot", "TARVE_SNAPSHOT").is_some_and(|path| !path.is_empty())
        || option("inspect", "TARVE_INSPECT").is_some_and(|path| !path.is_empty())
}

/// The automation the command line or the environment asks for; `None` in the normal case.
pub(crate) fn read() -> Result<Option<Automation>, String> {
    let script = option("script", "TARVE_SCRIPT");
    let snapshot = option("snapshot", "TARVE_SNAPSHOT").filter(|path| !path.is_empty());
    let inspect = option("inspect", "TARVE_INSPECT").filter(|path| !path.is_empty());
    if script.is_none() && snapshot.is_none() && inspect.is_none() {
        return Ok(None);
    }
    let keep = std::env::args_os().any(|arg| arg == "--tarve-keep")
        || std::env::var("TARVE_KEEP").is_ok_and(|keep| keep == "1");
    Ok(Some(Automation {
        steps: parse(script.as_deref().unwrap_or(""))?,
        snapshot,
        inspect,
        keep,
    }))
}

/// What the app thread hands the script.
enum Answer {
    Ready,
    Inspect(Box<InspectAnswer>),
    Captured(Option<String>),
}

/// The app thread's side of a running script.
pub(crate) struct Script {
    answers: Sender<Answer>,
    failure: Arc<Mutex<Option<String>>>,
}

impl Script {
    /// The first frame is drawn.
    pub(crate) fn ready(&self) {
        let _ = self.answers.send(Answer::Ready);
    }

    /// An inspect's answer: the script's when it asked for it.
    pub(crate) fn inspected(&self, answer: Box<InspectAnswer>) {
        if answer.request_id.starts_with(REQUEST) {
            let _ = self.answers.send(Answer::Inspect(answer));
        }
    }

    pub(crate) fn captured(&self, captured: Captured) {
        if captured.request_id.starts_with(REQUEST) {
            let _ = self.answers.send(Answer::Captured(captured.error));
        }
    }

    /// The step that failed, if one did.
    pub(crate) fn failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Automation {
    /// Runs the script on its own thread, sending through `host`.
    pub(crate) fn start(self, host: Host) -> Script {
        let (answers, receiver) = mpsc::channel();
        let failure = Arc::new(Mutex::new(None));
        let record = failure.clone();
        let closer = host.clone();
        let keep = self.keep;
        let spawned = std::thread::Builder::new()
            .name("tarve-script".into())
            .spawn(move || {
                let mut runner = Runner {
                    host,
                    answers: receiver,
                    next: 0,
                };
                if let Err(message) = runner.run(&self) {
                    *record.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(format!("tarve-script: {message}"));
                }
                if !self.keep {
                    let _ = runner.host.send(Command::Close);
                }
            });
        if let Err(error) = spawned {
            *failure.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(format!("tarve-script: no thread to run on: {error}"));
            if !keep {
                let _ = closer.send(Command::Close);
            }
        }
        Script { answers, failure }
    }
}

struct Runner {
    host: Host,
    answers: Receiver<Answer>,
    next: u64,
}

impl Runner {
    fn run(&mut self, automation: &Automation) -> Result<(), String> {
        self.wait_ready()?;
        let mut snapshot = self.settle()?;
        for step in &automation.steps {
            match step {
                Step::Click(text) | Step::Hover(text) => {
                    let (x, y) = find_by_text(&snapshot.nodes, text)
                        .ok_or_else(|| format!("no node shows {text:?}"))?;
                    self.input("move", Some((x, y)), None, None, None)?;
                    if matches!(step, Step::Click(_)) {
                        self.input("down", None, None, None, Some(1))?;
                        self.input("up", None, None, None, None)?;
                    }
                }
                Step::Move(x, y) => self.input("move", Some((*x, *y)), None, None, None)?,
                Step::Down => self.input("down", None, None, None, None)?,
                Step::Up => self.input("up", None, None, None, None)?,
                Step::Wheel(delta) => self.input("wheel", None, Some(*delta), None, None)?,
                Step::Type(text) => {
                    if !text.is_empty() {
                        self.input("text", None, None, Some(text.clone()), None)?;
                    }
                }
                Step::Key(key) => self.input("key", None, None, Some(key.clone()), None)?,
                Step::Wait(ms) => std::thread::sleep(Duration::from_millis(*ms)),
                Step::Capture(path) => self.capture(path)?,
            }
            snapshot = self.settle()?;
        }
        if let Some(path) = &automation.snapshot {
            self.capture(path)?;
        }
        if let Some(path) = &automation.inspect {
            // serde_json's error unwritten: its text would link the messages of serde_json's parser.
            let text = serde_json::to_string_pretty(&snapshot).map_err(|_| {
                format!("writing {path}: the snapshot holds a value JSON cannot hold")
            })?;
            std::fs::write(path, text).map_err(|error| format!("writing {path}: {error}"))?;
        }
        Ok(())
    }

    fn wait_ready(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.answers.recv_timeout(left) {
                Ok(Answer::Ready) => return Ok(()),
                Ok(_) => {}
                Err(_) => return Err("the window showed no first frame".into()),
            }
        }
    }

    fn request(&mut self) -> String {
        self.next += 1;
        format!("{REQUEST}{}", self.next)
    }

    /// The window's node tree and frame counters now.
    fn inspect(&mut self) -> Result<InspectSnapshot, String> {
        let request_id = self.request();
        self.host.send(Command::Inspect {
            request_id: request_id.clone(),
        })?;
        let deadline = Instant::now() + ANSWER_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.answers.recv_timeout(left) {
                Ok(Answer::Inspect(answer)) if answer.request_id == request_id => {
                    return Ok(answer.snapshot);
                }
                Ok(_) => {}
                Err(_) => return Err("the window did not answer an inspect".into()),
            }
        }
    }

    /// Waits until the frame counters hold still, so each step sees the previous step's result.
    fn settle(&mut self) -> Result<InspectSnapshot, String> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut previous = self.inspect()?;
        while previous.frames == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(16));
            previous = self.inspect()?;
        }
        let mut stable = 0;
        while stable < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(32));
            let current = self.inspect()?;
            let same = (current.frames, current.layouts, current.paints)
                == (previous.frames, previous.layouts, previous.paints);
            stable = if same { stable + 1 } else { 0 };
            previous = current;
        }
        Ok(previous)
    }

    fn input(
        &self,
        action: &str,
        at: Option<(f64, f64)>,
        delta_y: Option<f64>,
        text: Option<String>,
        click_count: Option<u32>,
    ) -> Result<(), String> {
        self.host.send(Command::Input {
            action: action.into(),
            x: at.map(|(x, _)| x),
            y: at.map(|(_, y)| y),
            delta: None,
            delta_x: None,
            delta_y,
            text,
            button: 0,
            click_count,
            data: None,
            effects: Vec::new(),
            pointer_type: None,
            long_press: false,
            phase: None,
            cursor: None,
        })
    }

    fn capture(&mut self, path: &str) -> Result<(), String> {
        let request_id = self.request();
        self.host.send(Command::Capture {
            path: path.to_string(),
            request_id,
        })?;
        let deadline = Instant::now() + ANSWER_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.answers.recv_timeout(left) {
                Ok(Answer::Captured(None)) => return Ok(()),
                Ok(Answer::Captured(Some(error))) => {
                    return Err(format!("capture {path}: {error}"));
                }
                Ok(_) => {}
                Err(_) => return Err(format!("capture {path}: no answer")),
            }
        }
    }
}

/// The middle of the node to click for `text`: exact match first, then substring; the smallest box
/// wins.
fn find_by_text(nodes: &[NodeSnapshot], text: &str) -> Option<(f64, f64)> {
    let label = |node: &NodeSnapshot| {
        node.control
            .as_ref()
            .map_or(node.text.as_str(), |control| control.label.as_str())
            .to_string()
    };
    let visible: Vec<&NodeSnapshot> = nodes
        .iter()
        .filter(|node| node.width > 0.0 && node.height > 0.0)
        .collect();
    let exact: Vec<&NodeSnapshot> = visible
        .iter()
        .copied()
        .filter(|node| label(node) == text)
        .collect();
    let matches = if exact.is_empty() {
        visible
            .into_iter()
            .filter(|node| label(node).contains(text))
            .collect()
    } else {
        exact
    };
    let node = matches
        .into_iter()
        .min_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))?;
    Some((node.x + node.width / 2.0, node.y + node.height / 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_reads_as_the_js_one_does() {
        assert_eq!(
            parse("click:Tasks; type: a ;key:esc;move:1,2;down;up;wheel:-3;wait:5;capture: x.png")
                .unwrap(),
            vec![
                Step::Click("Tasks".into()),
                Step::Type(" a ".into()),
                Step::Key("Escape".into()),
                Step::Move(1.0, 2.0),
                Step::Down,
                Step::Up,
                Step::Wheel(-3.0),
                Step::Wait(5),
                Step::Capture("x.png".into()),
            ]
        );
        assert!(parse("click:").is_err());
        assert!(parse("jump:1").is_err());
        assert!(parse("wheel:0").is_err());
    }

    #[test]
    fn the_smallest_exact_match_is_clicked() {
        let node = |x: f64, y: f64, width: f64, height: f64, text: &str, label: Option<&str>| {
            NodeSnapshot {
                animated_box: None,
                control: label.map(|label| tarve_native::host::Control {
                    label: label.into(),
                    ..Default::default()
                }),
                height,
                id: String::new(),
                kind: "view".into(),
                scroll: 0.0,
                scroll_max: 0.0,
                scroll_max_x: 0.0,
                scroll_max_y: 0.0,
                scroll_x: 0.0,
                scroll_y: 0.0,
                text: text.into(),
                virtual_list_anchor: None,
                width,
                x,
                y,
            }
        };
        let nodes = [
            node(0.0, 0.0, 100.0, 100.0, "Go", None),
            node(10.0, 10.0, 20.0, 10.0, "", Some("Go")),
            node(0.0, 0.0, 5.0, 5.0, "Go on", None),
            node(0.0, 0.0, 0.0, 5.0, "Go", None),
        ];
        assert_eq!(find_by_text(&nodes, "Go"), Some((20.0, 15.0)));
        assert_eq!(find_by_text(&nodes, "on"), Some((2.5, 2.5)));
        assert_eq!(find_by_text(&nodes, "missing"), None);
    }
}
