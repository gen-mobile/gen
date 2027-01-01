//! A body gen can move: device Functions `motion#pose` and `motion#move`.
//!
//! The body is on the other end of its own line link, with the
//! `gen-motion/1` protocol (docs/motion.md): a simulated one today
//! (github.com/gen-mobile/gen-motion; `tools/motion_stub.py` for tests).
//!
//!   gen:  {"type": "hello", "protocol": "gen-motion/1"}
//!   body: {"type": "hello", "protocol": "gen-motion/1", "source": name}
//!   gen:  {"type": "drive", "ms": n, "joints": {name: [angle, force], ...}}
//!   body: {"type": "body", "angles": {name: angle, ...}, "parts": [...],
//!          "points"?: {name: [forward, left, up], ...}}
//!   body: {"type": "error", "error": text}
//!
//! A `drive` says where the joints should be after `ms` milliseconds and the
//! strongest force to use; a joint it does not name is let go, and so is
//! every joint when no drive comes for 300 ms. Angles are in tenths of a
//! degree, forces in tenths of a newton metre. What gen asks for is
//! `motion.rs`'s business; here is the link, the clock, and the user's
//! touch, which ends a movement at once.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use serde_json::{json, Value};

use crate::appfunctions::code;
use crate::function::{registry, Error, Function, Implementation, Param, Registry, Type};
use crate::model::HostLink;
use crate::motion::{self, Angles, Command, Movement, Part, Plan, PACKAGE, STEP, STEP_MS};
use crate::photo;
use crate::timer::{ticks, TICK_HZ};

pub const PROTOCOL: &str = "gen-motion/1";
const HELLO_TICKS: u64 = 2 * TICK_HZ;
const DRIVE_TICKS: u64 = TICK_HZ;
/// Commands between two ticks of gen's clock.
const STEPS_PER_TICK: u64 = 1000 / TICK_HZ / STEP_MS;
/// How long a joint gets to arrive after its last command, and how long a
/// finished pose is held before gen lets go, in steps.
const SETTLE_STEPS: u64 = 20;
const HOLD_STEPS: u64 = 10;
/// The picture kept of a pose.
const PICTURE: (u32, u32) = (320, 400);

/// Shows the body where there is a screen (given one to show), and says
/// whether the user touched it to stop.
pub type Watch = Box<dyn FnMut(Option<&[Part]>) -> bool>;

static mut LINK: Option<Rc<RefCell<HostLink>>> = None;
static mut WATCH: Option<Watch> = None;

fn link() -> Result<Rc<RefCell<HostLink>>, Error> {
    // SAFETY: only the boot core runs kernel code, never re-entrantly.
    unsafe { (*(&raw const LINK)).clone() }.ok_or_else(|| unavailable("no body is connected"))
}

/// Who watches movements from now on.
pub fn watch(watch: Option<Watch>) {
    // SAFETY: as in `link`.
    unsafe { *(&raw mut WATCH) = watch };
}

fn show(parts: Option<&[Part]>) -> bool {
    // SAFETY: as in `link`; a watch does not call back into this module.
    unsafe { (*(&raw mut WATCH)).as_mut() }.is_some_and(|w| w(parts))
}

fn unavailable(message: impl ToString) -> Error {
    Error::App { code: code::SYSTEM_ERROR, message: message.to_string() }
}

/// Register the Functions if QEMU gave gen a body's console.
pub fn init(registry: &mut Registry) {
    let Some(console) = crate::console::Console::init_body() else { return };
    crate::println!("gen: motion: waiting for a body (gen-motion/1)");
    // SAFETY: as in `link`; set once at boot.
    unsafe { *(&raw mut LINK) = Some(HostLink::over(Box::new(console))) };
    register(registry);
}

/// The body as it last answered.
#[derive(Clone)]
struct Seen {
    angles: Angles,
    parts: Vec<Part>,
    /// Where its hands, face and so on are, in centimetres, for the model.
    points: Value,
}

fn hello(link: &mut HostLink) -> Result<(), Error> {
    let reply = link
        .request_within(json!({ "type": "hello", "protocol": PROTOCOL }), Some(HELLO_TICKS))
        .map_err(|e| unavailable(format!("the body did not answer: {e}")))?;
    if reply["protocol"] != PROTOCOL {
        return Err(unavailable("the body speaks another protocol"));
    }
    Ok(())
}

/// Send the commands for the next `ms`; joints not among them are let go.
fn drive(link: &mut HostLink, ms: u64, commands: &[Command]) -> Result<Seen, Error> {
    let joints: serde_json::Map<String, Value> =
        commands.iter().filter(|c| c.force > 0).map(|c| (c.joint.clone(), json!([c.angle, c.force]))).collect();
    let reply = link
        .request_within(json!({ "type": "drive", "ms": ms, "joints": joints }), Some(DRIVE_TICKS))
        .map_err(|e| unavailable(format!("the body did not answer: {e}")))?;
    let angles = reply["angles"].as_object().ok_or_else(|| unavailable("the body did not say where its joints are"))?;
    Ok(Seen {
        angles: angles.iter().filter_map(|(name, a)| Some((name.clone(), a.as_i64()?))).collect(),
        parts: motion::parts(&reply["parts"]),
        points: motion::points(&reply["points"]),
    })
}

/// A picture of the body in gen's album.
fn picture(parts: &[Part]) -> Result<String, Error> {
    let (w, h) = PICTURE;
    let mut pixels = vec![0xf4f4f6u32; (w * h) as usize];
    motion::draw(&mut pixels, w as usize, 0, h as usize, parts);
    let rgb = pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
    photo::album().add(w, h, rgb, PACKAGE).map(|p| p.url()).map_err(unavailable)
}

fn pose(args: &str) -> Result<String, Error> {
    if serde_json::from_str::<Value>(args).ok().filter(Value::is_object).is_none() {
        return Err(Error::InvalidArgument("motion#pose takes no arguments"));
    }
    let link = link()?;
    let mut link = link.borrow_mut();
    hello(&mut link)?;
    let seen = drive(&mut link, 0, &[])?;
    let joints: serde_json::Map<String, Value> = seen
        .angles
        .iter()
        .filter(|(name, _)| motion::limits(name).is_some())
        .map(|(name, a)| (name.clone(), json!(motion::degrees(*a))))
        .collect();
    Ok(json!({ "joints": joints, "where": seen.points, "photo": picture(&seen.parts)? }).to_string())
}

/// How a movement ended, other than by arriving.
enum Stopped {
    /// The user touched the screen.
    Touched,
    /// This joint was held back.
    HeldBack(String),
}

/// gen's clock while it moves a body: `STEP_MS` a step.
struct Pace {
    start: u64,
    steps: u64,
}

impl Pace {
    /// A step was sent: wait until the next is due. True on a whole tick.
    fn wait(&mut self) -> bool {
        self.steps += 1;
        if self.steps % STEPS_PER_TICK != 0 {
            return false;
        }
        let due = self.start + self.steps / STEPS_PER_TICK;
        while ticks() < due {
            // SAFETY: sleeps until the next interrupt.
            unsafe { core::arch::asm!("wfi") };
        }
        true
    }
}

fn go(link: &mut HostLink, plan: &Plan, movement: &mut Movement, seen: &mut Seen, taken: &mut usize, furthest: &mut Seen) -> Result<Option<Stopped>, Error> {
    let cell = |args: &str| registry().call(STEP, args).map_err(|e| format!("{e:?}"));
    let mut pace = Pace { start: ticks(), steps: 0 };
    show(Some(&seen.parts));
    let (stood, mut way) = (seen.angles.clone(), 0);
    for (i, pose) in plan.poses.iter().enumerate() {
        movement.head_for(pose, plan.least_steps, &seen.angles).map_err(unavailable)?;
        let last = i + 1 == plan.poses.len();
        // Steps since the last command arrived, and since the body did.
        let (mut waited, mut held) = (0, 0);
        loop {
            // Looked at before every command, drawn or not.
            if show(None) {
                return Ok(Some(Stopped::Touched));
            }
            let commands = movement.next(&seen.angles, cell).map_err(unavailable)?;
            if let Some(joint) = movement.held_back() {
                return Ok(Some(Stopped::HeldBack(String::from(joint))));
            }
            *seen = drive(link, STEP_MS, &commands)?;
            if pace.wait() && show(Some(&seen.parts)) {
                return Ok(Some(Stopped::Touched));
            }
            if !movement.commanded() {
                continue;
            }
            waited += 1;
            if !movement.settled(&seen.angles) && waited < SETTLE_STEPS {
                continue;
            }
            held += 1;
            if !last || held >= HOLD_STEPS {
                break;
            }
        }
        *taken += 1;
        let this = motion::apart(&stood, &seen.angles);
        if this >= way {
            (way, *furthest) = (this, seen.clone());
        }
    }
    Ok(None)
}

fn move_body(args: &str) -> Result<String, Error> {
    let plan = Plan::read(args).map_err(Error::InvalidArgument)?;
    if !registry().proved_by_gen(STEP) {
        return Err(unavailable("there is no proved Cell to keep the movement within its limits, so nothing moves"));
    }
    let link = link()?;
    let mut link = link.borrow_mut();
    hello(&mut link)?;
    let mut seen = drive(&mut link, 0, &[])?;
    let mut movement = Movement::default();
    let mut taken = 0;
    // The pose to show: a movement often ends where it began.
    let mut furthest = seen.clone();
    let ended = go(&mut link, &plan, &mut movement, &mut seen, &mut taken, &mut furthest);
    // However it ended, gen lets go of every joint before anything else.
    let after = drive(&mut link, 0, &[]);
    let stopped = ended?;
    after?;
    if stopped.is_some() {
        furthest = seen.clone();
    }
    let mut result = json!({
        "finished": stopped.is_none(),
        "poses": taken,
        "joints": movement.pose(&seen.angles),
        "where": furthest.points,
        "photo": picture(&furthest.parts)?,
    });
    match stopped {
        None => crate::println!("gen: motion: took {taken} pose(s): {}", result["joints"]),
        Some(Stopped::Touched) => {
            crate::println!("gen: motion: the user touched the screen; let go");
            result["stopped"] = json!("the user touched the screen to stop");
        }
        Some(Stopped::HeldBack(joint)) => {
            crate::println!("gen: motion: {joint} was held back; let go");
            result["stopped"] = json!(format!("{joint} was held back, so gen let go"));
        }
    }
    Ok(result.to_string())
}

fn register(registry: &mut Registry) {
    let function = |name: &str, instructions: String, params: Vec<Param>, f: crate::function::DeviceFn| Function {
        id: format!("{PACKAGE}#{name}"),
        instructions,
        params,
        returns: Type::Object,
        enabled: true,
        implementation: Implementation::Device(f),
        uses: 0,
        last_used: 0,
        provenance: Default::default(),
    };
    registry.register(function(
        "pose",
        String::from(
            "How the user's body stands now. Takes no arguments. Result: {\"joints\": {joint: degrees}, \
             \"where\": {part of the body: [forward, left, up]} in cm from the floor between the feet, \
             \"photo\": string (a gen-photo: URL of a drawing of the body, for an A2UI Image)}.",
        ),
        vec![],
        pose,
    ));
    registry.register(function(
        "move",
        format!(
            "Move the user's body, only as they asked. It takes the poses one after the other, holds the last for a moment \
             and is then let go. {}. Angles past a joint's range stop at its end. Repeat poses to wave or nod. \
             A joint you do not name is loose: name backFlexion and neckFlexion (0 is upright) when the arms are raised, or the body leans. \
             To reach something, such as the face, look at where the body is first (motion#pose), and at \"where\" in the result: \
             if it missed, move again with better angles, at most three times. \
             Result: {{\"finished\": boolean, \"stopped\"?: string (why it ended early; do not try again by yourself), \
             \"poses\": int (how many were taken), \"joints\": {{joint: degrees}}, \
             \"where\": as in motion#pose, \"photo\": string (a gen-photo: URL of a drawing, for an A2UI Image)}}, \
             these two of the pose furthest from where it began, or of where it stopped.",
            motion::describe()
        ),
        vec![
            Param {
                name: "poses",
                ty: Type::Object,
                required: true,
                schema: String::from("[{joint: degrees}]"),
                description: String::from("1 to 8; joints a pose leaves out stay as the one before had them"),
            },
            Param {
                name: "seconds",
                ty: Type::Int,
                required: false,
                schema: String::from("number"),
                description: String::from("the least time for each pose, at most 10; to move slowly"),
            },
        ],
        move_body,
    ));
}
