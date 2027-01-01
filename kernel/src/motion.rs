//! Moving a body: what may be asked of its joints, as plain functions
//! (docs/motion.md).
//!
//! A human body is a machine of many joints, and gen treats it as a device:
//! something on the other end of a link (`motion_link.rs`) that says where
//! its joints are and turns them when asked. What gen asks is decided one
//! joint and one step at a time by `motion#step`, a Cell that Lean has
//! proved to meet `proofs/Gen/Specs/MotionStep.lean`: no command leaves the
//! joint's range or goes faster or stronger than `JOINTS` says, and a joint
//! that is held back is let go for good.
//!
//! This module holds that table, reads what the model asks for, runs the
//! Cell over the joints, checks each answer again, and draws the body. It
//! is pure.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde_json::{json, Value};

pub const PACKAGE: &str = "motion";
pub const MOVE: &str = "motion#move";
/// The Cell that decides every command.
pub const STEP: &str = "motion#step";
/// What the Cell is first tried with.
pub const EXAMPLE: &str =
    r#"{"now":0,"want":900,"low":-400,"high":1700,"pace":45,"felt":3,"give":150,"force":250,"holding":1}"#;

/// The time between two commands.
pub const STEP_MS: u64 = 50;
const STEPS_PER_SECOND: i64 = 1000 / STEP_MS as i64;
/// How far a joint may be from its command, in tenths of a degree, before
/// gen takes it that something or someone holds it.
pub const GIVE: i64 = 150;
/// Poses in one movement, and how long one may be made to take.
const MAX_POSES: usize = 8;
const MAX_SECONDS: f64 = 10.0;

/// One joint of a person, with limits well inside what a healthy adult's
/// joint does, whatever body is on the link and whatever it says it can do.
pub struct Joint {
    pub name: &'static str,
    /// The range, in degrees.
    low: i64,
    high: i64,
    /// Degrees per second.
    speed: i64,
    /// The strongest force gen allows, in newton metres.
    force: i64,
    /// There is one on each side: `leftElbowFlexion`, `rightElbowFlexion`.
    sides: bool,
}

const fn joint(name: &'static str, low: i64, high: i64, speed: i64, force: i64, sides: bool) -> Joint {
    Joint { name, low, high, speed, force, sides }
}

/// 0 is standing upright, arms down, palms to the thighs.
pub static JOINTS: [Joint; 15] = [
    joint("neckFlexion", -40, 40, 45, 10, false),
    joint("neckRotation", -60, 60, 60, 6, false),
    joint("backFlexion", -15, 50, 30, 60, false),
    joint("backRotation", -30, 30, 30, 30, false),
    joint("ShoulderFlexion", -40, 170, 90, 30, true),
    joint("ShoulderAbduction", 0, 160, 90, 30, true),
    joint("ShoulderRotation", -80, 70, 90, 12, true),
    joint("ElbowFlexion", 0, 140, 120, 15, true),
    joint("ForearmRotation", -70, 70, 120, 5, true),
    joint("WristFlexion", -50, 60, 120, 4, true),
    joint("HandFlexion", 0, 80, 120, 2, true),
    joint("HipFlexion", -15, 100, 60, 60, true),
    joint("HipAbduction", -10, 40, 45, 40, true),
    joint("KneeFlexion", 0, 120, 90, 40, true),
    joint("AnkleFlexion", -30, 15, 60, 15, true),
];

/// The limits of the joint called `name`.
pub fn limits(name: &str) -> Option<&'static Joint> {
    JOINTS.iter().find(|j| match j.sides {
        false => j.name == name,
        true => name.strip_prefix("left").or(name.strip_prefix("right")) == Some(j.name),
    })
}

/// The joints as the model reads them.
pub fn describe() -> String {
    let list = |sides: bool| {
        let all: Vec<String> =
            JOINTS.iter().filter(|j| j.sides == sides).map(|j| format!("{} {}..{}", j.name, j.low, j.high)).collect();
        all.join(", ")
    };
    format!(
        "Joints, in degrees from standing with the arms down and the palms to the thighs: {}; \
         and with left or right in front, as in leftElbowFlexion: {}",
        list(false),
        list(true)
    )
}

/// Where a body's joints are, in tenths of a degree.
pub type Angles = Vec<(String, i64)>;

fn angle(angles: &Angles, name: &str) -> Option<i64> {
    angles.iter().find(|(n, _)| n == name).map(|(_, a)| *a)
}

/// How far apart two poses are: the angles between them, summed.
pub fn apart(a: &Angles, b: &Angles) -> i64 {
    a.iter().filter_map(|(name, x)| Some((angle(b, name)? - x).abs())).sum()
}

/// What the model asked for: poses to take one after the other, each some
/// joints and their angles in tenths of a degree, and the least time for
/// each in steps.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub poses: Vec<Vec<(String, i64)>>,
    pub least_steps: i64,
}

impl Plan {
    /// `{"poses": [{joint: degrees, ...}, ...], "seconds"?: number}`.
    pub fn read(args: &str) -> Result<Plan, &'static str> {
        let args: Value = serde_json::from_str(args).map_err(|_| "arguments are not a JSON object")?;
        let poses = args["poses"].as_array().ok_or("poses is a list of {joint: degrees}")?;
        if poses.is_empty() || poses.len() > MAX_POSES {
            return Err("poses holds 1 to 8 poses");
        }
        let poses = poses
            .iter()
            .map(|pose| {
                let pose = pose.as_object().filter(|p| !p.is_empty()).ok_or("a pose is {joint: degrees}, not empty")?;
                pose.iter()
                    .map(|(name, degrees)| {
                        limits(name).ok_or("a pose names a joint that gen does not move")?;
                        let degrees = degrees.as_f64().filter(|d| d.abs() <= 360.0).ok_or("an angle is a number of degrees")?;
                        Ok((name.clone(), (degrees * 10.0) as i64))
                    })
                    .collect()
            })
            .collect::<Result<_, &'static str>>()?;
        let seconds = match args.get("seconds") {
            None | Some(Value::Null) => 0.0,
            Some(s) => s.as_f64().filter(|s| (0.0..=MAX_SECONDS).contains(s)).ok_or("seconds is at most 10")?,
        };
        Ok(Plan { poses, least_steps: (seconds * STEPS_PER_SECOND as f64) as i64 })
    }
}

/// One command: where the joint should be (tenths of a degree), and the
/// strongest force to get it there (tenths of a newton metre). 0 lets go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub joint: String,
    pub angle: i64,
    pub force: i64,
}

struct Active {
    name: String,
    limits: &'static Joint,
    now: i64,
    want: i64,
    pace: i64,
    holding: bool,
}

/// A movement under way: the joints gen has taken hold of.
#[derive(Default)]
pub struct Movement {
    active: Vec<Active>,
}

impl Movement {
    /// Head for `pose`. Joints of earlier poses that it does not name stay
    /// where they were asked to be. All joints arrive together, as slowly as
    /// `least_steps` and each one's speed limit ask.
    pub fn head_for(&mut self, pose: &[(String, i64)], least_steps: i64, felt: &Angles) -> Result<(), String> {
        for (name, want) in pose {
            let limits = limits(name).ok_or("gen does not move this joint")?;
            let at = angle(felt, name).ok_or_else(|| format!("this body has no {name}"))?;
            match self.active.iter_mut().find(|a| a.name == *name) {
                Some(active) => active.want = *want,
                // A body at rest may be a little outside the range gen
                // uses; commands start inside it.
                None => self.active.push(Active {
                    name: name.clone(),
                    limits,
                    now: at.clamp(limits.low * 10, limits.high * 10),
                    want: *want,
                    pace: 0,
                    holding: true,
                }),
            }
        }
        let steps = self.active.iter().map(|a| ceil_div(a.way(), a.fastest())).max().unwrap_or(0).max(least_steps).max(1);
        for a in &mut self.active {
            a.pace = ceil_div(a.way(), steps);
        }
        Ok(())
    }

    /// The next command for every joint, from the Cell, `step`. An answer
    /// outside the limits is an error, and then nothing may be sent.
    pub fn next(&mut self, felt: &Angles, mut step: impl FnMut(&str) -> Result<String, String>) -> Result<Vec<Command>, String> {
        let mut commands = Vec::new();
        for a in &mut self.active {
            let felt = angle(felt, &a.name).ok_or_else(|| format!("the body no longer says where {} is", a.name))?;
            let (low, high, force) = (a.limits.low * 10, a.limits.high * 10, a.limits.force * 10);
            let args = json!({
                "now": a.now, "want": a.want, "low": low, "high": high, "pace": a.pace,
                "felt": felt, "give": GIVE, "force": force, "holding": a.holding as i64,
            });
            let out: Value = serde_json::from_str(&step(&args.to_string())?).map_err(|_| "the Cell's answer is not JSON")?;
            let field = |name: &str| out[name].as_i64().ok_or_else(|| format!("the Cell's answer has no {name}"));
            let (now, allowed, holding) = (field("now")?, field("force")?, field("holding")?);
            // Lean proved the program; this is for what compiled it.
            let fine = (low..=high).contains(&now)
                && (now - a.now).abs() <= a.pace
                && (0..=force).contains(&allowed)
                && (allowed == 0 || (a.holding && holding == 1));
            if !fine {
                return Err(format!("the command for {} is outside its limits", a.name));
            }
            (a.now, a.holding) = (now, holding == 1);
            commands.push(Command { joint: a.name.clone(), angle: now, force: allowed });
        }
        Ok(commands)
    }

    /// A joint that was held back, so that gen let go of it.
    pub fn held_back(&self) -> Option<&str> {
        self.active.iter().find(|a| !a.holding).map(|a| a.name.as_str())
    }

    /// Has every command got where it was going?
    pub fn commanded(&self) -> bool {
        self.active.iter().all(|a| a.way() == 0)
    }

    /// Is every joint within 3 degrees of its command?
    pub fn settled(&self, felt: &Angles) -> bool {
        self.active.iter().all(|a| angle(felt, &a.name).is_some_and(|f| (f - a.now).abs() <= 30))
    }

    /// The joints gen moved and where they are, in degrees, for the model.
    pub fn pose(&self, felt: &Angles) -> Value {
        self.active.iter().filter_map(|a| Some((a.name.clone(), json!(degrees(angle(felt, &a.name)?))))).collect()
    }
}

impl Active {
    fn fastest(&self) -> i64 {
        self.limits.speed * 10 / STEPS_PER_SECOND
    }

    /// How far the command still has to go.
    fn way(&self) -> i64 {
        (self.want.clamp(self.limits.low * 10, self.limits.high * 10) - self.now).abs()
    }
}

fn ceil_div(a: i64, b: i64) -> i64 {
    (a + b - 1) / b
}

/// Tenths (of a degree, or of a centimetre) as wholes.
pub fn degrees(tenths: i64) -> i64 {
    (tenths + 5).div_euclid(10)
}

/// A pose in words for the user, such as `rightElbowFlexion 90°`.
pub fn words(args: &Value) -> String {
    let Some(poses) = args["poses"].as_array() else { return String::new() };
    let poses: Vec<String> = poses
        .iter()
        .map(|p| {
            let joints: Vec<String> = p.as_object().into_iter().flatten().map(|(n, d)| format!("{n} {d}°")).collect();
            joints.join(", ")
        })
        .collect();
    poses.join(" → ")
}

/// Where parts of the body are: `{name: [forward, left, up]}` in
/// millimetres, as the body says, to centimetres for the model. Empty if it
/// does not say.
pub fn points(value: &Value) -> Value {
    let read = |p: &Value| {
        let cm = |i: usize| p[i].as_i64().filter(|n| n.abs() <= 10_000).map(degrees);
        Some(json!([cm(0)?, cm(1)?, cm(2)?]))
    };
    let named = |name: &str| !name.is_empty() && name.len() <= 24 && name.bytes().all(|b| b.is_ascii_alphabetic());
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| named(name))
        .take(MAX_PARTS)
        .filter_map(|(name, p)| Some((name.clone(), read(p)?)))
        .collect()
}

// ------------------------------------------------------------ the picture

/// The picture a body draws of itself: this many units wide and tall.
pub const VIEW: (i64, i64) = (1600, 2000);
const MAX_PARTS: usize = 64;

/// A part of the body as seen: a thick line with round ends, and how light
/// it is (0 to 100).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    from: (i64, i64),
    to: (i64, i64),
    radius: i64,
    light: i64,
}

/// `[[x1, y1, x2, y2, radius, light], ...]`, the farthest first.
pub fn parts(value: &Value) -> Vec<Part> {
    let read = |p: &Value| {
        let n = |i: usize| p[i].as_i64().filter(|n| n.abs() <= 10_000);
        Some(Part { from: (n(0)?, n(1)?), to: (n(2)?, n(3)?), radius: n(4)?.clamp(1, 400), light: n(5)?.clamp(0, 100) })
    };
    value.as_array().into_iter().flatten().take(MAX_PARTS).filter_map(read).collect()
}

/// Draw the body on `pixels` (0x00RRGGBB), a picture `width` wide, scaled to
/// fit and centred between the rows `top` and `bottom`.
pub fn draw(pixels: &mut [u32], width: usize, top: usize, bottom: usize, parts: &[Part]) {
    let (w, h) = (width as i64, bottom as i64 - top as i64);
    if w <= 0 || h <= 0 {
        return;
    }
    // Units to pixels: times `num`, divided by `den`.
    let (num, den) = if w * VIEW.1 <= h * VIEW.0 { (w, VIEW.0) } else { (h, VIEW.1) };
    let (ox, oy) = ((w - VIEW.0 * num / den) / 2, (h - VIEW.1 * num / den) / 2);
    let at = |(x, y): (i64, i64)| (ox + x * num / den, oy + y * num / den);
    for part in parts {
        let ((ax, ay), (bx, by)) = (at(part.from), at(part.to));
        let r = (part.radius * num / den).max(2);
        let (dx, dy) = (bx - ax, by - ay);
        let long = dx * dx + dy * dy;
        for y in (ay.min(by) - r).max(0)..=(ay.max(by) + r).min(h - 1) {
            for x in (ax.min(bx) - r).max(0)..=(ax.max(bx) + r).min(w - 1) {
                let (px, py) = (x - ax, y - ay);
                // The nearest point of the line, in 1/1024 of its length.
                let t = if long == 0 { 0 } else { ((px * dx + py * dy) * 1024 / long).clamp(0, 1024) };
                let (ex, ey) = (px - dx * t / 1024, py - dy * t / 1024);
                let d = ex * ex + ey * ey;
                if d > r * r {
                    continue;
                }
                // Darker toward the edge, so that parts stand apart.
                let light = (55 + part.light * 45 / 100) * (100 - 45 * d / (r * r)) / 100;
                let colour = [224, 172, 140].map(|c: i64| (c * light / 100) as u32);
                if let Some(p) = pixels.get_mut((top as i64 + y) as usize * width + x as usize) {
                    *p = colour[0] << 16 | colour[1] << 8 | colour[2];
                }
            }
        }
    }
}
