//! The interfaces between the Generator and a language model, and between it
//! and the tools that build Cells. `model.rs` holds the kernel's backends;
//! the browser demo (site/wasm) compiles this same file and brings its own.

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone)]
pub struct Message {
    pub role: &'static str, // "user" or "assistant"
    pub content: String,
}

/// How a model describes a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// A2UI messages and Function calls as JSON.
    A2ui,
    /// Short Markdown that gen turns into A2UI (kernel/src/sketch.rs), for
    /// small models.
    Sketch,
}

pub trait ModelBackend {
    /// Complete a conversation and return the model's text.
    fn complete(&mut self, system: &str, messages: &[Message]) -> Result<String, String>;

    /// Complete a conversation that must not leave this device, or fail. A
    /// backend that sends what it is given elsewhere keeps this default.
    fn complete_here(&mut self, _system: &str, _messages: &[Message]) -> Result<String, String> {
        Err(String::from("no model on this device"))
    }

    /// Would `complete_here` work now?
    fn is_here(&mut self) -> bool {
        false
    }

    /// What to call this model where gen says who wrote something.
    fn name(&mut self) -> String {
        String::from("an unnamed model")
    }

    /// The language of screens this model is asked to write. One that
    /// writes sketches also writes formulas (kernel/src/formula.rs)
    /// instead of Cells.
    fn dialect(&mut self) -> Dialect {
        Dialect::A2ui
    }

    /// Do a little of the work that is best done before the next request;
    /// is there more?
    fn idle(&mut self) -> bool {
        false
    }

    /// Complete the conversation that decides the next screen. `partial`
    /// sees the reply as it grows, if the backend can tell.
    fn screen(&mut self, system: &str, messages: &[Message], _partial: &mut dyn FnMut(&str)) -> Result<String, String> {
        self.complete(system, messages)
    }

    /// Can this model write down speech now? The other three work only
    /// then, in this order, once per utterance.
    fn can_hear(&mut self) -> bool {
        false
    }

    /// An utterance begins.
    fn listen(&mut self) -> Result<(), String> {
        Err(String::from("this model cannot hear"))
    }

    /// The next piece of it, at 16 kHz; is there room for more?
    fn hear(&mut self, _samples: &[i16]) -> Result<bool, String> {
        self.listen().map(|()| false)
    }

    /// It is over: the words. `partial` sees them as they come.
    fn heard(&mut self, _partial: &mut dyn FnMut(&str)) -> Result<String, String> {
        self.listen().map(|()| String::new())
    }
}

pub trait Toolchain {
    /// Assemble position-independent AArch64 source into raw machine code.
    fn assemble(&mut self, source: &str) -> Result<Vec<u8>, String>;

    /// The spec of a Function that must be generated with a proof
    /// (docs/verification.md), or `None` for an ordinary Cell.
    fn spec(&mut self, _id: &str) -> Option<Spec> {
        None
    }

    /// Functions that have a spec, with a one-line description each, so the
    /// Generator can call them with the right arguments before they exist.
    fn specs(&mut self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// Check a model's program and proof against `id`'s spec and compile
    /// the program. `args` are the arguments of the call being tested.
    /// `generated` is the spec object of a generated spec (JSON), or
    /// `None` for a spec kept with the system.
    fn prove(
        &mut self,
        _id: &str,
        _program: &str,
        _proof: &str,
        _args: &str,
        _generated: Option<&str>,
    ) -> Result<Proved, String> {
        Err(String::from("this toolchain has no proof checker"))
    }

    /// Does this toolchain bring a Function registry of its own? If not,
    /// gen asks the official one over its own network.
    fn has_registry(&self) -> bool {
        false
    }

    /// Bundles a Function registry offers for `id`, as JSON text, newest
    /// first (docs/registry.md). gen checks every byte itself; the
    /// toolchain only fetches them. Empty when there is no registry.
    fn registry_find(&mut self, _id: &str) -> Vec<String> {
        Vec::new()
    }

    /// The Cell language (Lean source) if this toolchain can check proofs.
    fn prover(&mut self) -> Option<String> {
        None
    }

    /// Check a generated spec (JSON): Lean must accept its examples and
    /// reject its wrong answers. Returns the spec as Lean source and the
    /// theorem an implementation must prove.
    fn check_spec(&mut self, _spec: &str) -> Result<(String, String), String> {
        Err(String::from("this toolchain has no proof checker"))
    }
}

/// No tools for making Cells on this device or beside it.
pub struct NoToolchain;

impl Toolchain for NoToolchain {
    fn assemble(&mut self, _source: &str) -> Result<Vec<u8>, String> {
        Err(String::from("no assembler is connected"))
    }
}

/// What the model must prove, in Lean.
pub struct Spec {
    /// The Lean source of the spec.
    pub spec: String,
    /// The Lean source of the Cell language (`Gen.Cell`).
    pub language: String,
    /// The theorem the proof must state, such as
    /// `theorem cell_correct : Gen.Specs.MoneySplit.spec cell`.
    pub theorem: String,
    /// For a generated spec, the spec object (JSON) the user confirmed.
    pub generated: Option<String>,
}

/// A program whose proof Lean accepted, compiled.
pub struct Proved {
    pub code: Vec<u8>,
    pub params: Vec<String>,
    /// Lean's result for the test arguments: the Cell must write exactly this.
    pub expected: String,
}
