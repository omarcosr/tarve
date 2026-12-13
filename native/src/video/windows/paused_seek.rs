//! Seeks made while paused, until the picture at the target is in. With an audio
//! stream selected, the Media Engine (mfmediaengine 10.0.26100.8521) sometimes reports
//! such a seek done and never produces its picture (7 of 48 seeks; none of 142
//! without audio), and a seek to the same time does nothing. So the seek is made again
//! by way of another position, and the app hears `seeked` once the picture is in, as
//! the reader path and browsers fire it. A stuck target often stays stuck by way of
//! one position (three redos by the same one failed), but came by way of the other
//! side in each of the 3 cases measured: the redos take each side in turn.
//!
//! A picture is told by its frame: the engine gives a paused seek's picture the time
//! asked (or the first picture's, before it), and gives none for a seek within the
//! frame on screen. Without a known frame
//! rate (or a video stream) no picture is waited for.
use std::time::{Duration, Instant};

/// A paused seek's picture comes before its `seeked` or soon after (within 34 ms in
/// 95 of 101 measured); none this long after means the engine dropped it.
const PICTURE_WITHIN: Duration = Duration::from_millis(150);
/// How far from the target a redone seek goes first, on each side (at least a frame).
const DETOUR: f64 = 0.25;
/// A time this little before a frame starts is that frame's: picture times come in
/// 100 ns units, rounded down. The engine itself counts 0.3995 at 30 fps as frame 11.
const FRAME_SLACK: f64 = 1e-6;
/// Redone at most this often (each side twice; at most 2 were needed in 100 seeks);
/// then the engine's picture stays.
const REDOS: u8 = 4;

/// What the player does next: seek the engine, tell the app `seeked`, copy the
/// engine's picture once more.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Then {
    pub(super) seek: Option<f64>,
    pub(super) seeked: bool,
    pub(super) redraw: bool,
}

#[derive(Default)]
pub(super) struct PausedSeeks(Option<Seek>);

#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// Made once a redo's seek is done: with one engine seek at a time, each
    /// `seeked` is known to be the redo's or this one's.
    Queued,
    /// The app's own seek.
    Asked,
    /// A redo on its way to the detour.
    Detour,
    /// A redo on its way back to the target.
    Back,
}

struct Seek {
    target: f64,
    /// The time the engine gives the target's picture.
    picture_time: f64,
    /// The duration when asked: the detour stays within it.
    end: Option<f64>,
    /// Frames per second of the video (`watched` only with one).
    frame_rate: f64,
    /// Its picture is waited for.
    watched: bool,
    step: Step,
    /// When the current step's `seeked` came.
    settled: Option<Instant>,
    /// The picture at the target came.
    pictured: bool,
    redos: u8,
}

impl PausedSeeks {
    /// The app seeks to `target`; `shown` is the time of the picture on screen, `first`
    /// that of the video's first picture, and `frame_rate` the video's frames per
    /// second. Whether the engine seeks now.
    pub(super) fn ask(
        &mut self,
        target: f64,
        paused: bool,
        end: Option<f64>,
        shown: Option<f64>,
        first: Option<f64>,
        frame_rate: Option<f64>,
    ) -> bool {
        let queued = self.0.as_ref().is_some_and(Seek::redoing);
        // A seek before the first picture gets that picture, with its time.
        let picture_time = first.map_or(target, |first| target.max(first));
        // No picture comes at or past the end, nor within the frame already shown;
        // before the first picture none is waited for either: that one is on its way.
        let watched = paused
            && end.is_none_or(|end| target < end)
            && first.is_some()
            && frame_rate.is_some_and(|rate| {
                shown.is_none_or(|shown| frame(shown, rate) != frame(picture_time, rate))
            });
        self.0 = (watched || queued).then_some(Seek {
            target,
            picture_time,
            end,
            frame_rate: frame_rate.unwrap_or_default(),
            watched,
            step: if queued { Step::Queued } else { Step::Asked },
            settled: None,
            pictured: false,
            redos: 0,
        });
        !queued
    }

    /// The engine finished a seek.
    pub(super) fn seeked(&mut self, now: Instant, playing: bool) -> Then {
        let Some(seek) = self.0.as_mut() else {
            return Then {
                seeked: true,
                ..Then::default()
            };
        };
        match seek.seeked(now) {
            Some(next) => Then {
                seek: Some(next),
                ..Then::default()
            },
            None => self.tick(now, playing),
        }
    }

    /// A seek's picture or `seeked` is still to come.
    pub(super) fn pending(&self) -> bool {
        self.0.is_some()
    }

    /// A new picture at `pts` seconds: whether it is shown.
    pub(super) fn picture(&mut self, pts: f64) -> bool {
        self.0.as_mut().is_none_or(|seek| seek.picture(pts))
    }

    /// Over once the picture is in, none is waited for, or the redos ran out; until
    /// then a dropped picture is asked for again.
    pub(super) fn tick(&mut self, now: Instant, playing: bool) -> Then {
        let Some(seek) = self.0.as_mut() else {
            return Then::default();
        };
        if seek.over(now, playing) {
            // The redos ran out: the engine's own picture, whatever its time.
            let redraw = !playing && seek.watched && !seek.pictured;
            self.0 = None;
            return Then {
                seeked: true,
                redraw,
                ..Then::default()
            };
        }
        Then {
            seek: if playing { None } else { seek.redo(now) },
            ..Then::default()
        }
    }
}

impl Seek {
    /// Where to seek next: a redo's way back, or this seek once the redo's is done.
    fn seeked(&mut self, now: Instant) -> Option<f64> {
        match self.step {
            Step::Queued => self.step = Step::Asked,
            Step::Detour => self.step = Step::Back,
            Step::Asked | Step::Back => {
                self.settled = Some(now);
                return None;
            }
        }
        Some(self.target)
    }

    fn picture(&mut self, pts: f64) -> bool {
        if !self.watched {
            return true;
        }
        let at_target = frame(pts, self.frame_rate) == frame(self.picture_time, self.frame_rate);
        self.pictured |= at_target;
        at_target
    }

    fn redo(&mut self, now: Instant) -> Option<f64> {
        let dropped = self.watched
            && !self.pictured
            && self
                .settled
                .is_some_and(|at| now.duration_since(at) >= PICTURE_WITHIN);
        if !dropped || self.redos == REDOS {
            return None;
        }
        self.redos += 1;
        self.settled = None;
        self.step = Step::Detour;
        let distance = DETOUR.max(1.0 / self.frame_rate) * f64::from(self.redos.div_ceil(2));
        let (below, above) = (self.target - distance, self.target + distance);
        let end = self.end.unwrap_or(f64::MAX);
        Some(if (self.redos % 2 == 1 || above >= end) && below >= 0.0 {
            below
        } else {
            above.min(end)
        })
    }

    /// A redo's seek, or one waiting for it, is under way.
    fn redoing(&self) -> bool {
        self.step != Step::Asked && self.settled.is_none()
    }

    fn over(&self, now: Instant, playing: bool) -> bool {
        self.settled.is_some_and(|at| {
            playing
                || !self.watched
                || self.pictured
                || (self.redos == REDOS && now.duration_since(at) >= PICTURE_WITHIN)
        })
    }
}

/// The time of the video's first picture, as the engine's pictures tell it: the
/// picture no seek came before, or a seek's own picture later than the time sought
/// (a seek before the first picture gets that picture; any other the time asked).
/// Pictures after a seek's own one tell nothing, nor one while playing: playing goes
/// past any time.
pub(super) struct FirstPicture {
    time: Option<f64>,
    /// What the next picture comes after: no seek (`None`), or a seek to that time.
    next: Option<Option<f64>>,
}

impl Default for FirstPicture {
    fn default() -> Self {
        Self {
            time: None,
            next: Some(None),
        }
    }
}

impl FirstPicture {
    pub(super) fn time(&self) -> Option<f64> {
        self.time
    }

    /// The engine seeks to `time`.
    pub(super) fn sought(&mut self, time: f64) {
        self.next = Some(Some(time));
    }

    /// A new picture at `pts` seconds (not the one on screen again).
    pub(super) fn picture(&mut self, pts: f64, playing: bool) {
        if let Some(sought) = self.next.take()
            && self.time.is_none()
            && sought.is_none_or(|sought| !playing && pts > sought + FRAME_SLACK)
        {
            self.time = Some(pts);
        }
    }
}

/// The frame of a time, counted from 0.
fn frame(time: f64, frame_rate: f64) -> f64 {
    ((time + FRAME_SLACK) * frame_rate).floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    const END: Option<f64> = Some(2.0);
    const RATE: Option<f64> = Some(30.0);
    const FIRST: Option<f64> = Some(0.0);

    fn seeked() -> Then {
        Then {
            seeked: true,
            ..Then::default()
        }
    }

    #[test]
    fn a_dropped_picture_is_fetched_again_before_seeked() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(1.5, true, END, Some(2.0), FIRST, RATE));
        assert_eq!(
            seeks.seeked(start, false),
            Then::default(),
            "no picture yet"
        );
        assert_eq!(
            seeks.tick(start, false),
            Then::default(),
            "it may still come"
        );
        let late = start + PICTURE_WITHIN;
        let detour = seeks.tick(late, false).seek.expect("none came: redone");
        assert!(
            (detour - 1.5).abs() >= 0.25,
            "a seek to the same time does nothing"
        );
        assert!(!seeks.picture(detour), "the detour's picture is not shown");
        assert_eq!(
            seeks.seeked(late, false).seek,
            Some(1.5),
            "back to the target"
        );
        assert!(seeks.picture(1.5));
        assert_eq!(seeks.seeked(late, false), seeked(), "seeked once");
        assert_eq!(seeks.tick(late + PICTURE_WITHIN, false), Then::default());
    }

    #[test]
    fn a_picture_still_dropped_is_fetched_by_way_of_the_other_side() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(0.5, true, END, Some(1.5), FIRST, RATE));
        seeks.seeked(start, false);
        let mut now = start;
        let mut detours = Vec::new();
        for _ in 0..2 {
            now += PICTURE_WITHIN;
            detours.push(seeks.tick(now, false).seek.expect("no picture: redone"));
            assert_eq!(seeks.seeked(now, false).seek, Some(0.5));
            assert_eq!(seeks.seeked(now, false), Then::default(), "still none");
        }
        assert!(
            detours[0] < 0.5 && detours[1] > 0.5,
            "one redo on each side of the target: {detours:?}"
        );
        assert!(seeks.picture(0.5));
        assert_eq!(seeks.tick(now, false), seeked());
    }

    #[test]
    fn a_picture_with_its_seeked_needs_no_redo() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(0.5, true, END, Some(2.0), FIRST, RATE));
        assert!(seeks.picture(0.5));
        assert_eq!(seeks.seeked(start, false), seeked());
        assert_eq!(
            seeks.tick(start + PICTURE_WITHIN * 2, false),
            Then::default()
        );
    }

    #[test]
    fn redos_stop_when_the_engine_never_delivers() {
        let mut now = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(0.1, true, Some(0.2), None, FIRST, RATE));
        let mut then = seeks.seeked(now, false);
        let mut redos = 0;
        while !then.seeked {
            now += PICTURE_WITHIN;
            then = seeks.tick(now, false);
            if let Some(detour) = then.seek {
                assert!(detour <= 0.2, "the detour stays within the video");
                redos += 1;
                assert!(redos < 10, "redone without end");
                assert_eq!(seeks.seeked(now, false).seek, Some(0.1));
                then = seeks.seeked(now, false);
            }
        }
        assert!(redos > 0);
        assert!(then.redraw, "the engine's picture after all");
    }

    #[test]
    fn a_seek_during_a_redo_waits_for_it_and_is_seeked_once() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(1.5, true, END, Some(2.0), FIRST, RATE));
        seeks.seeked(start, false);
        let late = start + PICTURE_WITHIN;
        assert!(seeks.tick(late, false).seek.is_some(), "redone");
        assert!(
            !seeks.ask(0.5, true, END, Some(2.0), FIRST, RATE),
            "made once the redo's seek is done"
        );
        let mut reported = 0;
        let redo = seeks.seeked(late, false);
        reported += usize::from(redo.seeked);
        assert_eq!(
            redo.seek,
            Some(0.5),
            "then this seek, not the redo's way back"
        );
        assert!(seeks.picture(0.5));
        let own = seeks.seeked(late, false);
        reported += usize::from(own.seeked);
        assert_eq!(own.seek, None);
        assert_eq!(
            seeks.tick(late + PICTURE_WITHIN * 4, false),
            Then::default()
        );
        assert_eq!(reported, 1, "one seeked for the one seek");
    }

    #[test]
    fn seeks_at_or_past_the_end_are_not_redone() {
        for target in [2.0, 5.0] {
            let start = Instant::now();
            let mut seeks = PausedSeeks::default();
            assert!(seeks.ask(target, true, END, Some(0.5), FIRST, RATE));
            assert_eq!(
                seeks.seeked(start, false),
                seeked(),
                "{target}: no picture to wait for"
            );
            assert_eq!(
                seeks.tick(start + PICTURE_WITHIN * 4, false),
                Then::default(),
                "{target}: not redone"
            );
        }
    }

    #[test]
    fn a_late_picture_of_another_time_is_not_the_targets() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(1.5, true, END, Some(2.0), FIRST, RATE));
        seeks.seeked(start, false);
        assert!(
            seeks.ask(0.5, true, END, Some(2.0), FIRST, RATE),
            "no redo under way"
        );
        assert!(!seeks.picture(1.5), "the seek before's picture, late");
        assert_eq!(seeks.seeked(start, false), Then::default(), "still waits");
        assert!(
            seeks.tick(start + PICTURE_WITHIN, false).seek.is_some(),
            "and is redone"
        );
    }

    #[test]
    fn a_seek_to_the_picture_shown_waits_for_nothing() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(0.5, true, END, Some(0.5), FIRST, RATE));
        assert_eq!(seeks.seeked(start, false), seeked());
        assert_eq!(
            seeks.tick(start + PICTURE_WITHIN * 4, false),
            Then::default()
        );
    }

    #[test]
    fn playing_ends_the_wait_for_a_picture() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(0.5, true, END, Some(2.0), FIRST, RATE));
        assert_eq!(seeks.seeked(start, false), Then::default());
        assert_eq!(
            seeks.tick(start, true),
            seeked(),
            "play() was called meanwhile"
        );
    }

    #[test]
    fn a_one_frame_step_waits_for_its_picture() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(8.0 / 30.0, true, END, Some(7.0 / 30.0), FIRST, RATE));
        assert!(!seeks.picture(0.233_333_3), "the frame before, still told");
        assert_eq!(
            seeks.seeked(start, false),
            Then::default(),
            "its picture is waited for"
        );
        assert!(
            seeks.tick(start + PICTURE_WITHIN, false).seek.is_some(),
            "and fetched again when dropped"
        );
    }

    #[test]
    fn a_seek_within_the_frame_shown_waits_for_nothing() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(0.5417, true, END, Some(0.55), FIRST, Some(24.0)));
        assert_eq!(seeks.seeked(start, false), seeked());
        assert_eq!(
            seeks.tick(start + PICTURE_WITHIN * 4, false),
            Then::default()
        );
    }

    #[test]
    fn without_a_known_frame_rate_nothing_is_waited_for() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(
            seeks.ask(0.5, true, END, Some(1.5), FIRST, None),
            "audio alone, say"
        );
        assert_eq!(seeks.seeked(start, false), seeked());
        assert_eq!(
            seeks.tick(start + PICTURE_WITHIN * 4, false),
            Then::default()
        );
    }

    #[test]
    fn a_seek_before_the_first_picture_takes_that_picture() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(0.01, true, END, Some(0.5), Some(2.0 / 30.0), RATE));
        assert!(
            seeks.picture(0.066_666_6),
            "the first picture is the target's"
        );
        assert_eq!(seeks.seeked(start, false), seeked());
        assert!(seeks.ask(0.0, true, END, Some(0.066_666_6), Some(2.0 / 30.0), RATE));
        assert_eq!(
            seeks.seeked(start, false),
            seeked(),
            "already shown: nothing to wait for"
        );
    }

    #[test]
    fn a_step_into_the_next_frame_from_late_in_one_waits_for_its_picture() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(0.412, true, END, Some(0.3995), FIRST, RATE));
        assert!(!seeks.picture(0.3995), "frame 11, still told");
        assert_eq!(
            seeks.seeked(start, false),
            Then::default(),
            "frame 12 is waited for"
        );
    }

    #[test]
    fn the_first_picture_is_the_one_no_seek_came_before() {
        let mut first = FirstPicture::default();
        first.picture(1.0 / 15.0, true);
        first.picture(0.5, true);
        assert_eq!(
            first.time(),
            Some(1.0 / 15.0),
            "autoplay's first picture too"
        );
    }

    #[test]
    fn a_seeks_own_picture_and_the_playing_after_it_are_not_the_first() {
        let mut first = FirstPicture::default();
        first.sought(1.0);
        first.picture(1.0, false);
        first.picture(1.0 + 1.0 / 30.0, true);
        first.picture(1.4, true);
        assert_eq!(first.time(), None, "pictures played after seek(1.0)");
        first.sought(0.2);
        first.picture(0.6, true);
        assert_eq!(
            first.time(),
            None,
            "seek(0.2) then play(): its picture can be missed"
        );
        first.sought(0.5);
        first.picture(0.499_999_9, false);
        assert_eq!(first.time(), None, "stamped a hair early");
        first.sought(0.0);
        first.picture(1.0 / 15.0, false);
        assert_eq!(
            first.time(),
            Some(1.0 / 15.0),
            "a seek before the first picture"
        );
    }

    #[test]
    fn before_any_picture_none_is_waited_for() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(0.5, true, END, None, None, RATE));
        assert_eq!(seeks.seeked(start, false), seeked());
    }

    #[test]
    fn a_redo_of_a_sparse_video_goes_at_least_a_frame_away() {
        let start = Instant::now();
        let mut seeks = PausedSeeks::default();
        assert!(seeks.ask(1.0, true, END, Some(0.0), FIRST, Some(2.0)));
        seeks.seeked(start, false);
        let detour = seeks
            .tick(start + PICTURE_WITHIN, false)
            .seek
            .expect("redone");
        assert!((detour - 1.0).abs() >= 0.5, "another frame: {detour}");
    }
}
