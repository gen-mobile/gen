//! The model backend: the one interface between gen and a language model.
//!
//! Everything above it (the Generator) builds requests and parses text. Where
//! the model runs is a backend detail: `HostBridge` asks a process on the
//! host; `local_model::Local` runs a model on the device's own cores.
//!
//! The same host link also offers a `Toolchain` (an assembler for Cells).
//! It sits behind its own interface so it can move on-device separately.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

use serde_json::{json, Value};

use crate::console::Console;

pub use crate::model_api::*;

/// A byte pipe that carries lines: a virtio-console to the host, or the
/// console gen gives a guest (`guest::GuestLink`).
pub trait LineLink {
    fn send_line(&mut self, line: &str);
    /// The next complete line, if one has arrived.
    fn try_line(&mut self) -> Option<String>;
    /// Is the other end there? A link that can come and go (the debug
    /// bridge's model stream) says no while it is gone, and requests fail
    /// instead of waiting forever.
    fn connected(&self) -> bool {
        true
    }
    /// Nothing has arrived: let time pass until something might have.
    fn idle(&mut self) {
        // SAFETY: sleeps until the next interrupt.
        unsafe { core::arch::asm!("wfi") };
    }
}

impl LineLink for Console {
    fn send_line(&mut self, line: &str) {
        Console::send_line(self, line)
    }
    fn try_line(&mut self) -> Option<String> {
        Console::try_line(self)
    }
}

/// Request/response over a line link, one JSON line each way.
pub struct HostLink {
    console: Box<dyn LineLink>,
    next_id: u64,
    /// The last request sent, as sent: a terminal on the other end may echo
    /// it back.
    sent: String,
}

impl HostLink {
    pub fn new(console: Console) -> Rc<RefCell<HostLink>> {
        Self::over(Box::new(console))
    }

    pub fn over(console: Box<dyn LineLink>) -> Rc<RefCell<HostLink>> {
        Rc::new(RefCell::new(HostLink { console, next_id: 1, sent: String::new() }))
    }

    /// Is the other end there now?
    pub fn connected(&self) -> bool {
        self.console.connected()
    }

    pub fn request(&mut self, request: Value) -> Result<Value, String> {
        self.request_within(request, None)
    }

    /// Like `request`, but give up after `ticks` timer ticks without a
    /// reply (`timer::TICK_HZ` per second).
    pub fn request_within(&mut self, request: Value, ticks: Option<u64>) -> Result<Value, String> {
        if !self.console.connected() {
            return Err(String::from("no model connected"));
        }
        let id = self.send(request);
        let deadline = ticks.map(|t| crate::timer::ticks() + t);
        loop {
            if let Some(reply) = self.poll(id) {
                return reply;
            }
            if !self.console.connected() {
                return Err(String::from("the model link went away"));
            }
            if deadline.is_some_and(|d| crate::timer::ticks() >= d) {
                return Err(String::from("no reply in time"));
            }
            self.console.idle();
        }
    }

    /// Send a request without waiting; `poll` with the id it returns.
    pub fn send(&mut self, mut request: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        request["id"] = json!(id);
        self.sent = request.to_string();
        self.console.send_line(&self.sent);
        id
    }

    /// The reply to request `id`, if it has arrived. Lines that are not it
    /// (a terminal's echo of a request, a late answer to an older one) are
    /// dropped.
    pub fn poll(&mut self, id: u64) -> Option<Result<Value, String>> {
        while let Some(line) = self.console.try_line() {
            if line == self.sent {
                continue; // our own request, echoed
            }
            let reply: Value = match serde_json::from_str(&line) {
                Ok(reply) => reply,
                Err(e) => return Some(Err(alloc::format!("bad reply: {e}"))),
            };
            if reply["id"].as_u64() != Some(id) {
                continue;
            }
            if reply["type"] == "error" {
                return Some(Err(String::from(reply["error"].as_str().unwrap_or("host error"))));
            }
            return Some(Ok(reply));
        }
        None
    }
}

/// A model reached through the host: see `tools/model_bridge.py`.
pub struct HostBridge {
    link: Rc<RefCell<HostLink>>,
    /// Whether the model there can hear, once it was asked.
    hears: Option<bool>,
    /// The model's name and the language of its screens, once asked.
    about: Option<(String, Dialect)>,
    /// The utterance so far; it goes to the host in one piece.
    speech: Vec<i16>,
}

/// The longest utterance the host is sent.
const MAX_SPEECH: usize = 30 * crate::speech::RATE as usize;

impl HostBridge {
    pub fn new(link: Rc<RefCell<HostLink>>) -> Self {
        HostBridge { link, hears: None, about: None, speech: Vec::new() }
    }
}

impl HostBridge {
    fn about(&mut self) -> (String, Dialect) {
        let mut link = self.link.borrow_mut();
        if !link.connected() {
            // Another host may come.
            self.about = None;
        }
        if self.about.is_none()
            && let Ok(reply) = link.request_within(json!({ "type": "about" }), Some(2 * crate::timer::TICK_HZ))
        {
            let name = String::from(reply["model"].as_str().unwrap_or("a model on the host"));
            self.about = Some((name, if reply["dialect"] == "sketch" { Dialect::Sketch } else { Dialect::A2ui }));
        }
        self.about.clone().unwrap_or((String::from("a model on the host"), Dialect::A2ui))
    }
}

impl ModelBackend for HostBridge {
    fn name(&mut self) -> String {
        self.about().0
    }

    fn dialect(&mut self) -> Dialect {
        self.about().1
    }

    fn complete(&mut self, system: &str, messages: &[Message]) -> Result<String, String> {
        let messages: Vec<Value> = messages
            .iter()
            .map(|m| json!({ "role": m.role, "content": m.content }))
            .collect();
        let reply = self
            .link
            .borrow_mut()
            .request(json!({ "type": "complete", "system": system, "messages": messages }))?;
        Ok(String::from(reply["text"].as_str().unwrap_or("")))
    }

    fn can_hear(&mut self) -> bool {
        let mut link = self.link.borrow_mut();
        if !link.connected() {
            // Another host may come.
            self.hears = None;
            return false;
        }
        *self.hears.get_or_insert_with(|| {
            let reply = link.request_within(json!({ "type": "hears" }), Some(2 * crate::timer::TICK_HZ));
            reply.is_ok_and(|r| r["hears"] == true)
        })
    }

    fn listen(&mut self) -> Result<(), String> {
        self.speech.clear();
        Ok(())
    }

    fn hear(&mut self, samples: &[i16]) -> Result<bool, String> {
        let room = MAX_SPEECH - self.speech.len();
        self.speech.extend_from_slice(&samples[..samples.len().min(room)]);
        Ok(self.speech.len() < MAX_SPEECH)
    }

    fn heard(&mut self, _partial: &mut dyn FnMut(&str)) -> Result<String, String> {
        let mut hex = String::with_capacity(self.speech.len() * 4);
        for byte in core::mem::take(&mut self.speech).iter().flat_map(|s| s.to_le_bytes()) {
            hex.extend([byte >> 4, byte & 15].map(|n| char::from_digit(n as u32, 16).unwrap_or('0')));
        }
        let reply = self
            .link
            .borrow_mut()
            .request(json!({ "type": "transcribe", "rate": crate::speech::RATE, "format": "s16le", "data": hex }))?;
        Ok(String::from(reply["text"].as_str().unwrap_or("")))
    }
}

/// The host's assembler.
pub struct HostToolchain(pub Rc<RefCell<HostLink>>);

impl Toolchain for HostToolchain {
    fn assemble(&mut self, source: &str) -> Result<Vec<u8>, String> {
        let reply = self.0.borrow_mut().request(json!({ "type": "assemble", "source": source }))?;
        from_hex(reply["code"].as_str().ok_or("no code in reply")?)
    }

    fn spec(&mut self, id: &str) -> Option<Spec> {
        let reply = self.0.borrow_mut().request(json!({ "type": "spec", "function": id })).ok()?;
        let spec = reply.get("spec").filter(|s| !s.is_null())?;
        let text = |key: &str| String::from(spec[key].as_str().unwrap_or(""));
        Some(Spec { spec: text("spec"), language: text("language"), theorem: text("theorem"), generated: None })
    }

    fn prover(&mut self) -> Option<String> {
        let reply = self.0.borrow_mut().request(json!({ "type": "prover" })).ok()?;
        reply["available"].as_bool().filter(|a| *a)?;
        reply["language"].as_str().map(String::from)
    }

    fn check_spec(&mut self, spec: &str) -> Result<(String, String), String> {
        let spec: Value = serde_json::from_str(spec).map_err(|e| e.to_string())?;
        let reply = self.0.borrow_mut().request(json!({ "type": "check_spec", "spec": spec }))?;
        let text = |key: &str| reply[key].as_str().map(String::from).ok_or_else(|| alloc::format!("no {key} in reply"));
        Ok((text("lean")?, text("theorem")?))
    }

    fn has_registry(&self) -> bool {
        self.0
            .borrow_mut()
            .request(json!({ "type": "registry" }))
            .is_ok_and(|r| r["available"].as_bool() == Some(true))
    }

    fn registry_find(&mut self, id: &str) -> Vec<String> {
        let Ok(reply) = self.0.borrow_mut().request(json!({ "type": "registry_find", "function": id })) else {
            return Vec::new();
        };
        reply["bundles"].as_array().into_iter().flatten().map(Value::to_string).collect()
    }

    fn specs(&mut self) -> Vec<(String, String)> {
        let Ok(reply) = self.0.borrow_mut().request(json!({ "type": "specs" })) else {
            return Vec::new();
        };
        reply["specs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| Some((String::from(s["id"].as_str()?), String::from(s["description"].as_str()?))))
            .collect()
    }

    fn prove(&mut self, id: &str, program: &str, proof: &str, args: &str, generated: Option<&str>) -> Result<Proved, String> {
        let mut request = json!({
            "type": "prove", "function": id, "program": program, "proof": proof, "args": args,
        });
        if let Some(spec) = generated {
            request["spec"] = serde_json::from_str(spec).map_err(|e| e.to_string())?;
        }
        let reply = self.0.borrow_mut().request(request)?;
        Ok(Proved {
            code: from_hex(reply["code"].as_str().ok_or("no code in reply")?)?,
            params: reply["params"]
                .as_array()
                .ok_or("no params in reply")?
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
            expected: String::from(reply["expected"].as_str().ok_or("no expected result in reply")?),
        })
    }
}

fn from_hex(hex: &str) -> Result<Vec<u8>, String> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("zz"), 16).map_err(|_| String::from("bad hex")))
        .collect()
}
