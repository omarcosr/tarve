use super::*;
use std::sync::mpsc::{Receiver, Sender, channel};

/// What the scripted backend saw, in order: kinds started and their rates (interval and
/// latency, µs).
#[derive(Debug, PartialEq)]
enum Call {
    Start(Kind, u32, u32),
    Rate(Kind, u32, u32),
    Stop(Kind),
}

/// A backend whose sensors report only what the test pushes through their sinks.
#[derive(Default)]
struct Scripted {
    sinks: Mutex<HashMap<Kind, Sink>>,
    calls: Mutex<Vec<Call>>,
    refuse: Mutex<Option<String>>,
}

struct ScriptedStream {
    kind: Kind,
    backend: Arc<Scripted>,
}

impl Stream for ScriptedStream {
    fn set_rate(&mut self, rate: Rate) {
        self.backend.calls.lock().unwrap().push(Call::Rate(
            self.kind,
            rate.interval_us,
            rate.latency_us,
        ));
    }
}

impl Drop for ScriptedStream {
    fn drop(&mut self) {
        self.backend.sinks.lock().unwrap().remove(&self.kind);
        self.backend
            .calls
            .lock()
            .unwrap()
            .push(Call::Stop(self.kind));
    }
}

struct Handle(Arc<Scripted>);

impl Backend for Handle {
    fn availability(&self) -> Vec<(Kind, Info)> {
        Vec::new()
    }

    fn start(&self, kind: Kind, rate: Rate, sink: Sink) -> Result<Box<dyn Stream>, String> {
        if let Some(reason) = self.0.refuse.lock().unwrap().clone() {
            return Err(reason);
        }
        self.0
            .calls
            .lock()
            .unwrap()
            .push(Call::Start(kind, rate.interval_us, rate.latency_us));
        self.0.sinks.lock().unwrap().insert(kind, sink);
        Ok(Box::new(ScriptedStream {
            kind,
            backend: self.0.clone(),
        }))
    }
}

impl Handle {
    fn sink(&self, kind: Kind) -> Sink {
        self.0
            .sinks
            .lock()
            .unwrap()
            .get(&kind)
            .cloned()
            .expect("a started sensor")
    }

    fn push(&self, kind: Kind, time: f64, value: f64) {
        push(&self.sink(kind), time, value);
    }

    fn calls(&self) -> Vec<Call> {
        std::mem::take(&mut *self.0.calls.lock().unwrap())
    }
}

fn push(sink: &Sink, time: f64, value: f64) {
    sink.push(Reading {
        time,
        values: [value, 0.0, 0.0, 0.0],
    });
}

type Event = (String, Vec<u8>);

fn hub() -> (Hub, Handle, Receiver<Event>) {
    let (send, events): (Sender<Event>, _) = channel();
    let send = Mutex::new(send);
    let hub = Hub::new(Box::new(move |channel, bytes| {
        let _ = send
            .lock()
            .unwrap()
            .send((channel.to_str().unwrap().to_string(), bytes.to_vec()));
    }));
    (hub, Handle(Arc::new(Scripted::default())), events)
}

/// `sensors.readings` decoded: (id, [(time, first value)]) per subscription.
fn decode(bytes: &[u8]) -> Vec<(u32, Vec<(f64, f64)>)> {
    let mut out = Vec::new();
    let mut at = 0;
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let f64_at = |at: usize| f64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    while at < bytes.len() {
        let (id, count) = (u32_at(at), u32_at(at + 4) as usize);
        at += 8;
        let readings = (0..count)
            .map(|index| {
                let reading = at + index * READING_BYTES;
                (f64_at(reading), f64_at(reading + 8))
            })
            .collect();
        at += count * READING_BYTES;
        out.push((id, readings));
    }
    out
}

const WAIT: Duration = Duration::from_secs(5);

fn next(events: &Receiver<Event>) -> Event {
    events.recv_timeout(WAIT).expect("an event within 5 s")
}

fn error(event: Event) -> (u32, String) {
    let (channel, bytes) = event;
    assert_eq!(channel, "sensors.error");
    (
        u32::from_le_bytes(bytes[..4].try_into().unwrap()),
        String::from_utf8(bytes[4..].to_vec()).unwrap(),
    )
}

#[test]
fn one_stream_per_kind_runs_at_the_fastest_interval_and_shortest_batch_and_stops_with_the_last() {
    let (hub, backend, _events) = hub();
    let slow = hub
        .subscribe(&backend, Kind::Accelerometer, 100_000, 50)
        .unwrap();
    let fast = hub
        .subscribe(&backend, Kind::Accelerometer, 10_000, 20)
        .unwrap();
    let slower = hub
        .subscribe(&backend, Kind::Accelerometer, 200_000, 80)
        .unwrap();
    assert_eq!(
        backend.calls(),
        [
            Call::Start(Kind::Accelerometer, 100_000, 50_000),
            Call::Rate(Kind::Accelerometer, 10_000, 20_000)
        ]
    );
    assert!(hub.unsubscribe(fast));
    assert_eq!(
        backend.calls(),
        [Call::Rate(Kind::Accelerometer, 100_000, 50_000)]
    );
    assert!(hub.unsubscribe(slow));
    assert_eq!(
        backend.calls(),
        [Call::Rate(Kind::Accelerometer, 200_000, 80_000)]
    );
    assert!(!hub.idle());
    assert!(hub.unsubscribe(slower));
    assert_eq!(backend.calls(), [Call::Stop(Kind::Accelerometer)]);
    assert!(!hub.unsubscribe(slower), "an ended subscription is gone");
    assert!(
        hub.idle(),
        "no sensor and no thread once nothing is subscribed"
    );
}

#[test]
fn readings_arrive_in_one_event_per_batch_each_subscription_at_its_own_interval() {
    let (hub, backend, events) = hub();
    // A batch time far above the time the pushes below take, so they all fall in one batch.
    let every = hub
        .subscribe(&backend, Kind::Gyroscope, 10_000, 1000)
        .unwrap();
    let half = hub
        .subscribe(&backend, Kind::Gyroscope, 20_000, 1000)
        .unwrap();
    let light = hub
        .subscribe(&backend, Kind::Light, 1_000_000, 1000)
        .unwrap();
    // A gyroscope reading every 10 ms, and light changes far faster than its interval.
    for n in 0..6 {
        backend.push(Kind::Gyroscope, 1000.0 + f64::from(n) * 10.0, f64::from(n));
    }
    backend.push(Kind::Light, 1000.0, 5.0);
    backend.push(Kind::Light, 1001.0, 6.0);
    let (channel, bytes) = next(&events);
    assert_eq!(channel, "sensors.readings");
    let gyro = |values: &[u32]| {
        values
            .iter()
            .map(|n| (1000.0 + f64::from(*n) * 10.0, f64::from(*n)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        decode(&bytes),
        [
            (every, gyro(&[0, 1, 2, 3, 4, 5])),
            (half, gyro(&[0, 2, 4])),
            (light, vec![(1000.0, 5.0), (1001.0, 6.0)]),
        ]
    );
    hub.shutdown();
    assert!(hub.idle());
}

#[test]
fn a_batch_waits_for_its_time_then_carries_everything_pending() {
    let (hub, backend, events) = hub();
    let id = hub.subscribe(&backend, Kind::StepCounter, 1, 500).unwrap();
    let start = Instant::now();
    backend.push(Kind::StepCounter, 1.0, 10.0);
    backend.push(Kind::StepCounter, 2.0, 11.0);
    let (_, bytes) = next(&events);
    assert!(
        start.elapsed() >= Duration::from_millis(500),
        "sent before its batch time"
    );
    assert_eq!(decode(&bytes), [(id, vec![(1.0, 10.0), (2.0, 11.0)])]);
    backend.push(Kind::StepCounter, 3.0, 12.0);
    assert_eq!(decode(&next(&events).1), [(id, vec![(3.0, 12.0)])]);
    hub.shutdown();
}

#[test]
fn a_sensor_that_fails_ends_its_subscriptions_with_the_reason_after_what_was_pending() {
    let (hub, backend, events) = hub();
    let first = hub.subscribe(&backend, Kind::Proximity, 1, 10_000).unwrap();
    let second = hub.subscribe(&backend, Kind::Proximity, 1, 10_000).unwrap();
    backend.push(Kind::Proximity, 7.0, 3.0);
    backend.sink(Kind::Proximity).fail("unplugged");
    assert_eq!(
        decode(&next(&events).1),
        [(first, vec![(7.0, 3.0)]), (second, vec![(7.0, 3.0)])]
    );
    for id in [first, second] {
        assert_eq!(error(next(&events)), (id, "unplugged".to_string()));
    }
    // The failed stream is dropped at the next call, and a new subscription starts it again.
    let again = hub.subscribe(&backend, Kind::Proximity, 1, 10).unwrap();
    assert_eq!(
        backend.calls(),
        [
            Call::Start(Kind::Proximity, 1, 10_000_000),
            Call::Stop(Kind::Proximity),
            Call::Start(Kind::Proximity, 1, 10_000)
        ]
    );
    assert!(hub.unsubscribe(again));
    assert!(hub.idle());
}

#[test]
fn after_shutdown_a_late_subscribe_starts_nothing_until_opened_again() {
    let (hub, backend, _events) = hub();
    let id = hub.subscribe(&backend, Kind::Light, 1, 10).unwrap();
    hub.shutdown();
    assert!(!hub.unsubscribe(id), "shutdown ended it");
    assert_eq!(
        hub.subscribe(&backend, Kind::Light, 1, 10),
        Err("sensors: the app has closed".to_string())
    );
    assert_eq!(
        backend.calls(),
        [Call::Start(Kind::Light, 1, 10_000), Call::Stop(Kind::Light)]
    );
    assert!(hub.idle());
    hub.open();
    let again = hub.subscribe(&backend, Kind::Light, 1, 10).unwrap();
    assert!(hub.unsubscribe(again));
}

#[test]
fn a_sensor_that_cannot_start_leaves_nothing_subscribed() {
    let (hub, backend, _events) = hub();
    *backend.0.refuse.lock().unwrap() = Some("no such sensor".into());
    assert_eq!(
        hub.subscribe(&backend, Kind::Magnetometer, 1000, 10),
        Err("no such sensor".to_string())
    );
    assert!(hub.idle());
}

#[test]
fn each_subscription_is_sent_at_its_own_batch_time() {
    let (hub, backend, events) = hub();
    let now = hub.subscribe(&backend, Kind::Light, 1, 0).unwrap();
    let later = hub.subscribe(&backend, Kind::Light, 1, 60_000).unwrap();
    backend.push(Kind::Light, 1.0, 5.0);
    assert_eq!(
        decode(&next(&events).1),
        [(now, vec![(1.0, 5.0)])],
        "the batch of a minute waits"
    );
    assert!(hub.unsubscribe(later));
    hub.shutdown();
}

#[test]
fn in_the_background_no_sensor_runs_and_subscriptions_resume_with_the_app() {
    let (hub, backend, events) = hub();
    let motion = hub
        .subscribe(&backend, Kind::Accelerometer, 10_000, 0)
        .unwrap();
    let light = hub.subscribe(&backend, Kind::Light, 1, 0).unwrap();
    let stale = backend.sink(Kind::Accelerometer);
    backend.calls();
    hub.pause();
    let stopped = backend.calls();
    assert_eq!(stopped.len(), 2);
    assert!(
        stopped.contains(&Call::Stop(Kind::Accelerometer))
            && stopped.contains(&Call::Stop(Kind::Light))
    );
    assert!(hub.idle(), "no sensor and no thread in the background");
    // A subscribe in the background checks its sensor can start, and runs nothing.
    let spin = hub.subscribe(&backend, Kind::Gyroscope, 5_000, 0).unwrap();
    assert_eq!(
        backend.calls(),
        [
            Call::Start(Kind::Gyroscope, 5_000, 0),
            Call::Stop(Kind::Gyroscope)
        ]
    );
    assert!(hub.idle());
    assert!(hub.unsubscribe(light));
    // What a stopping sensor still reports in the background is never delivered.
    push(&stale, 1.0, 1.0);
    hub.resume(&backend);
    let started = backend.calls();
    assert_eq!(started.len(), 2);
    assert!(
        started.contains(&Call::Start(Kind::Accelerometer, 10_000, 0))
            && started.contains(&Call::Start(Kind::Gyroscope, 5_000, 0))
    );
    backend.push(Kind::Accelerometer, 2.0, 2.0);
    assert_eq!(decode(&next(&events).1), [(motion, vec![(2.0, 2.0)])]);
    backend.push(Kind::Gyroscope, 3.0, 3.0);
    assert_eq!(decode(&next(&events).1), [(spin, vec![(3.0, 3.0)])]);
    hub.shutdown();
    assert!(hub.idle());
}

#[test]
fn a_sensor_that_cannot_start_again_on_resume_ends_its_subscriptions() {
    let (hub, backend, events) = hub();
    let id = hub.subscribe(&backend, Kind::Proximity, 1, 0).unwrap();
    hub.pause();
    *backend.0.refuse.lock().unwrap() = Some("gone".into());
    hub.resume(&backend);
    assert_eq!(error(next(&events)), (id, "gone".to_string()));
    assert!(!hub.unsubscribe(id), "it ended");
    assert!(hub.idle());
}

#[test]
fn continuous_readings_keep_one_per_interval_whatever_the_sensors_rate() {
    let mut subscription = Subscription {
        id: 1,
        kind: Kind::Accelerometer,
        interval_us: 20_000,
        batch: Duration::ZERO,
        due: None,
        pending: Vec::new(),
        since: None,
    };
    // A sensor at 5 ms with jitter: one reading kept per 20 ms.
    let times = [0.0, 5.0, 10.0, 14.9, 19.0, 25.0, 30.0, 38.5, 41.0, 45.0];
    let kept: Vec<f64> = times
        .into_iter()
        .filter(|time| subscription.keeps(*time))
        .collect();
    assert_eq!(kept, [0.0, 19.0, 38.5]);
    // A gap (the sensor paused) starts the grid again rather than keeping a burst.
    assert!(subscription.keeps(500.0));
    assert!(!subscription.keeps(505.0));
    assert!(subscription.keeps(520.0));
}
