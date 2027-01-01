//! Signals gen may observe without being asked: notifications, mail and the
//! calendar.
//!
//! Signals come in from outside (on the debug bridge, `adb shell notify APP
//! TEXT` and `adb shell "signal PACKAGE 'JSON'"`; notifications also from the
//! external provider's apps) and wait in a small inbox per source. Each
//! source is a package of its own and a sensor (`permission::Kind::Sensor`):
//! nobody reads its inbox, neither the model nor a Cell nor gen's own
//! anticipation, until the user allowed that source on gen's prompt. Its
//! `#list` Function is the only way in.
//!
//! The Generator's anticipation (kernel/src/anticipate.rs) reads the new
//! ones once, through those Functions, and may propose an Intent.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use serde_json::{json, Value};

use crate::anticipate::Signal;
use crate::function::{DeviceFn, Error, Function, Implementation, Param, Registry, Type};
use crate::{calendar, rtc, timer};

/// Where signals come from. Each one the user allows by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Notifications,
    Mail,
    Calendar,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Notifications, Source::Mail, Source::Calendar];

    /// The package the user allows or denies.
    pub fn package(self) -> &'static str {
        match self {
            Source::Notifications => "notifications",
            Source::Mail => "mail",
            Source::Calendar => "calendar",
        }
    }

    /// The Function that reads it.
    pub fn list(self) -> &'static str {
        match self {
            Source::Notifications => "notifications#list",
            Source::Mail => "mail#list",
            Source::Calendar => "calendar#list",
        }
    }

    pub fn of(package: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|s| s.package() == package)
    }
}

/// The newest signals kept per source; older ones are dropped.
const KEEP: usize = 16;
const MAX_FROM_CHARS: usize = 40;
const MAX_TITLE_CHARS: usize = 100;
const MAX_TEXT_CHARS: usize = 200;
/// An event becomes a signal again this long before it starts.
const REMIND_SECONDS: u64 = 30 * 60;
/// Events this close are told to the model beside the signals.
const UPCOMING_SECONDS: u64 = 24 * 3600;

enum Content {
    Notification { app: String, text: String },
    Mail { from: String, subject: String, text: String },
    /// Times are seconds since the Unix epoch.
    Event { title: String, place: String, start: u64, end: u64, reminded: bool },
}

struct Item {
    id: u64,
    content: Content,
    /// Uptime in ticks when it came in.
    at: u64,
}

struct Inbox {
    items: VecDeque<Item>,
    /// The id of its newest signal so far.
    last: u64,
    /// Every signal up to this id has been anticipated on.
    considered: u64,
}

impl Inbox {
    const fn new() -> Inbox {
        Inbox { items: VecDeque::new(), last: 0, considered: 0 }
    }
}

struct Signals {
    inboxes: [Inbox; Source::ALL.len()],
    /// The newest id of all sources: a proposal names its signals by id
    /// alone. Ids start at 1.
    last: u64,
}

static mut SIGNALS: Signals = Signals { inboxes: [const { Inbox::new() }; Source::ALL.len()], last: 0 };

fn all() -> &'static mut Signals {
    // SAFETY: only the boot core runs kernel code, never re-entrantly.
    unsafe { &mut *(&raw mut SIGNALS) }
}

fn inbox(source: Source) -> &'static mut Inbox {
    &mut all().inboxes[source as usize]
}

/// `text` on one line, at most `max` characters.
fn clean(text: &str, max: usize) -> String {
    let one_line: String = text.trim().chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    one_line.chars().take(max).collect()
}

fn add(source: Source, content: Content) -> u64 {
    let signals = all();
    signals.last += 1;
    let inbox = &mut signals.inboxes[source as usize];
    inbox.last = signals.last;
    inbox.items.push_back(Item { id: inbox.last, content, at: timer::ticks() });
    while inbox.items.len() > KEEP {
        inbox.items.pop_front();
    }
    inbox.last
}

/// A notification came in. Returns its id.
pub fn post(app: &str, text: &str) -> u64 {
    let id = add(Source::Notifications, Content::Notification {
        app: clean(app, MAX_FROM_CHARS),
        text: clean(text, MAX_TEXT_CHARS),
    });
    crate::println!("gen: notification {id} from {app}");
    id
}

/// A signal of `package` came in, as the JSON object its source sends
/// (docs/anticipation.md). Returns its id, or `None` for one gen has.
pub fn receive(package: &str, signal: &Value) -> Result<Option<u64>, &'static str> {
    let text = |key: &str, max: usize| clean(signal[key].as_str().unwrap_or(""), max);
    let source = Source::of(package).ok_or("no such source of signals")?;
    let content = match source {
        Source::Notifications => {
            return match (signal["app"].as_str(), signal["text"].as_str()) {
                (Some(app), Some(text)) => Ok(Some(post(app, text))),
                _ => Err("a notification has an app and a text"),
            };
        }
        Source::Mail => {
            let from = text("from", MAX_FROM_CHARS);
            let (subject, text) = (text("subject", MAX_TITLE_CHARS), text("text", MAX_TEXT_CHARS));
            if from.is_empty() || (subject.is_empty() && text.is_empty()) {
                return Err("a mail has from, and a subject or a text");
            }
            Content::Mail { from, subject, text }
        }
        Source::Calendar => {
            let (title, place) = (text("title", MAX_TITLE_CHARS), text("place", MAX_TITLE_CHARS));
            let (Some(start), Some(end)) = (signal["start"].as_u64(), signal["end"].as_u64()) else {
                return Err("an event has start and end, in seconds since 1970");
            };
            if title.is_empty() || end < start {
                return Err("an event has a title and ends after it starts");
            }
            let now = rtc::now();
            if end <= now {
                return Err("the event is over");
            }
            let known = inbox(source).items.iter().any(|i| {
                matches!(&i.content, Content::Event { title: t, start: s, end: e, .. } if *t == title && *s == start && *e == end)
            });
            if known {
                return Ok(None);
            }
            Content::Event { title, place, start, end, reminded: start <= now + REMIND_SECONDS }
        }
    };
    let id = add(source, content);
    crate::println!("gen: signal {id} from {package}");
    Ok(Some(id))
}

/// Time passes: events that are over go, and one about to start is a new
/// signal once more.
pub fn tick() {
    let now = rtc::now();
    let items = &mut inbox(Source::Calendar).items;
    items.retain(|i| !matches!(i.content, Content::Event { end, .. } if end <= now));
    let due = items.iter().position(|i| {
        matches!(i.content, Content::Event { start, reminded: false, .. } if start <= now + REMIND_SECONDS)
    });
    if let Some(mut item) = due.and_then(|i| items.remove(i)) {
        if let Content::Event { reminded, .. } = &mut item.content {
            *reminded = true;
        }
        let id = add(Source::Calendar, item.content);
        crate::println!("gen: signal {id} from calendar: an event is about to start");
    }
}

/// Has a signal come in from `source` that gen has not anticipated on yet?
pub fn fresh(source: Source) -> bool {
    let inbox = inbox(source);
    inbox.last > inbox.considered
}

/// The id anticipation has read `source` up to.
pub fn considered(source: Source) -> u64 {
    inbox(source).considered
}

/// Anticipation is done with every signal of `source` so far, read or not.
pub fn consider_all(source: Source) {
    let inbox = inbox(source);
    inbox.considered = inbox.last;
}

/// Is there Japanese in what waits? For gen's own use only, to pick the
/// language of its prompt: the signals themselves go nowhere from here.
pub fn fresh_text_has(wanted: impl Fn(&str) -> bool) -> bool {
    Source::ALL.into_iter().any(|source| {
        let inbox = inbox(source);
        inbox.items.iter().filter(|i| i.id > inbox.considered).any(|i| match &i.content {
            Content::Notification { app, text } => wanted(app) || wanted(text),
            Content::Mail { from, subject, text } => wanted(from) || wanted(subject) || wanted(text),
            Content::Event { title, place, .. } => wanted(title) || wanted(place),
        })
    })
}

/// Anticipation could not finish: the signals of `source` after `id` are
/// new again for its next look.
pub fn reconsider(source: Source, id: u64) {
    let inbox = inbox(source);
    inbox.considered = inbox.considered.min(id);
}

/// Forget everything, as on a new device (the conformance suite).
#[cfg_attr(not(feature = "conformance"), allow(dead_code))]
pub fn clear() {
    *all() = Signals { inboxes: [const { Inbox::new() }; Source::ALL.len()], last: 0 };
}

/// The signals in the result of `source`'s `#list`.
pub fn signals(source: Source, result: &str) -> Vec<Signal> {
    let value: Value = serde_json::from_str(result).unwrap_or(Value::Null);
    let key = match source {
        Source::Notifications => "notifications",
        Source::Mail => "mail",
        Source::Calendar => "events",
    };
    value[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| {
            let (from, text) = match source {
                Source::Notifications => (i["app"].as_str()?.to_string(), i["text"].as_str()?.to_string()),
                Source::Mail => (i["from"].as_str()?.to_string(), match (i["subject"].as_str()?, i["text"].as_str()?) {
                    ("", text) => text.to_string(),
                    (subject, "") => subject.to_string(),
                    (subject, text) => format!("{subject}: {text}"),
                }),
                Source::Calendar => (String::from("calendar"), event_text(i)?),
            };
            Some(Signal {
                id: i["id"].as_u64()?,
                source: String::from(source.package()),
                from,
                text,
                age_seconds: i["ageSeconds"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// An event of `calendar#list` in one line.
fn event_text(event: &Value) -> Option<String> {
    let mut text = format!("{}, {} to {}", event["title"].as_str()?, event["start"].as_str()?, event["end"].as_str()?);
    if let Some(place) = event["place"].as_str().filter(|p| !p.is_empty()) {
        text += &format!(", at {place}");
    }
    match event["startsInMinutes"].as_i64()? {
        m if m <= 0 => text += " (now)",
        m if m as u64 * 60 <= REMIND_SECONDS => text += &format!(" (starts in {m} minutes)"),
        _ => {}
    }
    Some(text)
}

/// The events of a `calendar#list` result that start within a day, in one
/// line each: what the model should know beside the signals.
pub fn upcoming(result: &str) -> Vec<String> {
    let value: Value = serde_json::from_str(result).unwrap_or(Value::Null);
    value["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["startsInMinutes"].as_i64().is_some_and(|m| m > 0 && m as u64 * 60 <= UPCOMING_SECONDS))
        .filter_map(event_text)
        .collect()
}

/// The items of `source` after the id `since` names, as the values `show`
/// makes of them.
fn items(source: Source, args: &str, show: impl Fn(&Item, u64) -> Value) -> Result<Vec<Value>, Error> {
    let args: Value = serde_json::from_str(args)
        .ok()
        .filter(Value::is_object)
        .ok_or(Error::InvalidArgument("the arguments are an object"))?;
    let since = match args.get("since") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().ok_or(Error::InvalidArgument("since is an id from this list, an integer"))?,
    };
    let now = timer::ticks();
    Ok(inbox(source)
        .items
        .iter()
        .filter(|i| i.id > since)
        .map(|i| show(i, now.saturating_sub(i.at) / timer::TICK_HZ))
        .collect())
}

fn list_notifications(args: &str) -> Result<String, Error> {
    let items = items(Source::Notifications, args, |i, age| match &i.content {
        Content::Notification { app, text } => json!({ "id": i.id, "app": app, "text": text, "ageSeconds": age }),
        _ => Value::Null,
    })?;
    Ok(json!({ "notifications": items }).to_string())
}

fn list_mail(args: &str) -> Result<String, Error> {
    let items = items(Source::Mail, args, |i, age| match &i.content {
        Content::Mail { from, subject, text } => {
            json!({ "id": i.id, "from": from, "subject": subject, "text": text, "ageSeconds": age })
        }
        _ => Value::Null,
    })?;
    Ok(json!({ "mail": items }).to_string())
}

fn list_events(args: &str) -> Result<String, Error> {
    let (now, offset) = (rtc::now(), rtc::offset());
    let mut starts: Vec<(u64, Value)> = items(Source::Calendar, args, |i, age| match &i.content {
        Content::Event { title, place, start, end, .. } => json!([start, {
            "id": i.id, "title": title, "place": place,
            "start": calendar::local(*start, offset).0,
            "end": calendar::local(*end, offset).0,
            // Rounded up: 30 means gen has reminded the model of it.
            "startsInMinutes": (*start as i64 - now as i64 + 59).div_euclid(60),
            "ageSeconds": age,
        }]),
        _ => Value::Null,
    })?
    .into_iter()
    .filter_map(|mut pair| Some((pair[0].as_u64()?, pair[1].take())))
    .collect();
    starts.sort_by_key(|(start, _)| *start);
    let events: Vec<Value> = starts.into_iter().map(|(_, event)| event).collect();
    Ok(json!({ "events": events }).to_string())
}

pub fn register(registry: &mut Registry) {
    let mut list = |source: Source, instructions: String, f: DeviceFn| {
        registry.register(Function {
            id: String::from(source.list()),
            instructions,
            params: vec![Param {
                name: "since",
                ty: Type::Int,
                required: false,
                schema: String::new(),
                description: String::from("only those with a larger id"),
            }],
            returns: Type::Object,
            enabled: true,
            implementation: Implementation::Device(f),
            uses: 0,
            last_used: 0,
            provenance: Default::default(),
        });
    };
    list(Source::Notifications, format!(
        "The notifications that came in, oldest first (the newest {KEEP}). \
         Result: {{\"notifications\": [{{\"id\": int, \"app\": string, \"text\": string, \"ageSeconds\": int}}]}}."
    ), list_notifications);
    list(Source::Mail, format!(
        "The mail that came in, oldest first (the newest {KEEP}), with the beginning of each text. \
         Result: {{\"mail\": [{{\"id\": int, \"from\": string, \"subject\": string, \"text\": string, \"ageSeconds\": int}}]}}."
    ), list_mail);
    list(Source::Calendar, String::from(
        "The user's calendar: events that are not over, soonest first. \
         Result: {\"events\": [{\"id\": int, \"title\": string, \"place\": string, \"start\": string, \"end\": string \
         (YYYY-MM-DD HH:MM weekday), \"startsInMinutes\": int, \"ageSeconds\": int}]}.",
    ), list_events);
}
