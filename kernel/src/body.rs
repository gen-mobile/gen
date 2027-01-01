//! The user's own body as a signal: heart rate and sleep, reduced to a few
//! named states (docs/anticipation.md, rules 7 and 8).
//!
//! A source sends one `Minute` at a time. What becomes of them is decided
//! by `body#reduce`, a Cell that Lean has proved to meet
//! `proofs/Gen/Specs/BodyReduce.lean`: it sees the minutes, and the only
//! things that come out for anyone else are the `State`s below. This
//! module keeps the minutes until then, hands the Cell its own three
//! counts from each minute to the next, and says the states in words. It
//! is pure: `signals.rs` holds the one instance.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde_json::{json, Value};

use crate::anticipate::{Proposal, Signal};

/// The Cell that reduces minutes to states.
pub const REDUCE: &str = "body#reduce";
/// What the Cell is first tried with: made up, so that no minute of the
/// user's is in what the model that writes it reads.
pub const EXAMPLE: &str = r#"{"asleep":0,"awake":29,"bpm":121,"racing":9,"slept":250,"still":1}"#;
/// Two days. Older minutes go.
const KEEP_MINUTES: usize = 2 * 24 * 60;
/// The Cell's counts at the start of a history, as the spec has them: gen
/// cannot know how long the user slept before it, so that is a full night.
const START: [i64; 3] = [300, 0, 0];
const COUNTS: [&str; 3] = ["slept", "awake", "racing"];

/// One minute of a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Minute {
    /// Minutes since 1970.
    pub at: u64,
    pub bpm: i64,
    pub still: bool,
    pub asleep: bool,
}

/// What gen may know about the user's body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The sleep that just ended had this many whole hours, and less than 5.
    ShortNight { hours: u8 },
    /// 10 minutes in a row of 120 beats or more, awake and still.
    RacingHeart,
}

impl State {
    fn kind(self) -> &'static str {
        match self {
            State::ShortNight { .. } => "shortNight",
            State::RacingHeart => "racingHeart",
        }
    }

    pub fn to_json(self) -> Value {
        match self {
            State::ShortNight { hours } => json!({ "state": self.kind(), "hours": hours }),
            State::RacingHeart => json!({ "state": self.kind() }),
        }
    }

    pub fn from_json(value: &Value) -> Option<State> {
        match value["state"].as_str()? {
            "shortNight" => Some(State::ShortNight { hours: value["hours"].as_u64()?.try_into().ok()? }),
            "racingHeart" => Some(State::RacingHeart),
            _ => None,
        }
    }

    pub fn words(self, ja: bool) -> String {
        match (self, ja) {
            (State::ShortNight { hours }, true) => format!("さっきまでの睡眠は{}時間未満でした", hours + 1),
            (State::ShortNight { hours }, false) => format!("You just slept less than {} hours", hours + 1),
            (State::RacingHeart, true) => String::from("動いていないのに、心拍の高い状態が10分続いています"),
            (State::RacingHeart, false) => String::from("Your heart has been racing for 10 minutes while you were still"),
        }
    }
}

/// What gen offers for each state. No model is asked: none needs to know,
/// and for so few states gen's own list did better than the small model
/// on the device (docs/anticipation.md).
/// A body it can move (`motion.rs`) it also offers to stretch.
pub fn proposals(states: &[(Signal, State)], events_ahead: bool, can_move: bool, ja: bool) -> Vec<Proposal> {
    let t = |ja_text: &'static str, en: &'static str| String::from(if ja { ja_text } else { en });
    let offer = |signal: &Signal, intent| Proposal { intent, because: signal.text.clone(), signals: alloc::vec![signal.id] };
    states
        .iter()
        .flat_map(|(signal, state)| {
            let stretch = can_move && matches!(state, State::ShortNight { .. });
            let intent = match state {
                State::ShortNight { .. } if events_ahead => {
                    t("次の予定を遅らせるメッセージの下書きを作って", "Draft a message to move my next event later")
                }
                State::ShortNight { .. } => t("今日を軽くするやることリストを作って", "Make a light to-do list for today"),
                State::RacingHeart => t("3分間の呼吸のガイドを出して", "Guide me through 3 minutes of breathing"),
            };
            let stretch = stretch.then(|| t("両腕をゆっくり上げて伸びをさせて", "Lift my arms slowly for a stretch"));
            [Some(intent), stretch].into_iter().flatten().map(|intent| offer(signal, intent)).collect::<Vec<_>>()
        })
        .collect()
}

/// The minutes waiting to be reduced, and the Cell's counts so far.
pub struct Body {
    waiting: VecDeque<Minute>,
    counts: [i64; 3],
    /// The newest minute that came in.
    newest: Option<u64>,
    /// The newest minute in the counts.
    reduced: Option<u64>,
}

impl Body {
    pub const fn new() -> Body {
        Body { waiting: VecDeque::new(), counts: START, newest: None, reduced: None }
    }

    /// Minutes came in: `{"minute": of the first, "samples": [[bpm, still,
    /// asleep], ...]}`, one per minute. Ones gen already has are skipped.
    pub fn receive(&mut self, value: &Value) -> Result<(), &'static str> {
        let first = value["minute"].as_u64().ok_or("minute is the first sample's minute since 1970")?;
        let samples = value["samples"].as_array().ok_or("samples is a list")?;
        let minutes: Option<Vec<Minute>> = samples
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let bpm = s[0].as_u64().filter(|b| *b <= 300)? as i64;
                let bit = |v: &Value| v.as_u64().filter(|b| *b <= 1).map(|b| b == 1);
                Some(Minute { at: first.checked_add(i as u64)?, bpm, still: bit(&s[1])?, asleep: bit(&s[2])? })
            })
            .collect();
        for minute in minutes.ok_or("a sample is [beats per minute, still 0|1, asleep 0|1]")? {
            if self.newest.is_some_and(|n| minute.at <= n) {
                continue;
            }
            self.newest = Some(minute.at);
            self.waiting.push_back(minute);
            if self.waiting.len() > KEEP_MINUTES {
                self.waiting.pop_front();
            }
        }
        Ok(())
    }

    pub fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Forget every minute and count: a new history starts with the next.
    pub fn forget(&mut self) {
        self.waiting.clear();
        self.counts = START;
        self.reduced = None;
    }

    /// Run the Cell, `step`, on every waiting minute, and forget them. The
    /// states it named, the newest of each kind. If the Cell fails, all
    /// minutes and counts are forgotten.
    pub fn reduce(&mut self, mut step: impl FnMut(&str) -> Result<String, String>) -> Result<Vec<State>, String> {
        let mut found: Vec<State> = Vec::new();
        while let Some(minute) = self.waiting.pop_front() {
            if self.reduced.is_some_and(|last| minute.at != last + 1) {
                // Nobody measured the minutes between: start over, as the
                // spec has it.
                self.counts = START;
            }
            match self.step(minute, &mut step) {
                Ok(states) => {
                    for state in states {
                        found.retain(|s| s.kind() != state.kind());
                        found.push(state);
                    }
                }
                Err(e) => {
                    self.forget();
                    return Err(e);
                }
            }
            self.reduced = Some(minute.at);
        }
        Ok(found)
    }

    fn step(&mut self, m: Minute, step: &mut impl FnMut(&str) -> Result<String, String>) -> Result<Vec<State>, String> {
        let [slept, awake, racing] = self.counts;
        let args = json!({
            "slept": slept, "awake": awake, "racing": racing,
            "bpm": m.bpm, "still": m.still as i64, "asleep": m.asleep as i64,
        });
        let out: Value = serde_json::from_str(&step(&args.to_string())?).map_err(|_| String::from("the result is not JSON"))?;
        // The result is not repeated here: an error goes to the log.
        let field = |name: &str| out[name].as_i64().ok_or_else(|| format!("the result has no {name}"));
        for (count, name) in self.counts.iter_mut().zip(COUNTS) {
            *count = field(name)?;
        }
        let mut states = Vec::new();
        if let hours @ 1..=4 = field("shortNight")? {
            states.push(State::ShortNight { hours: hours as u8 });
        }
        if field("racingHeart")? == 1 {
            states.push(State::RacingHeart);
        }
        Ok(states)
    }
}
