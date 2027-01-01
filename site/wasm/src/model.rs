//! The page's side of `kernel/src/model_api.rs`, instead of the kernel's
//! host bridge over virtio-console.

use alloc::string::String;
use alloc::vec::Vec;

use serde_json::{json, Value};

pub use crate::model_api::*;

/// The page's model: the fake model, a recorded one, or the Claude API.
pub struct JsModel;

impl ModelBackend for JsModel {
    fn complete(&mut self, system: &str, messages: &[Message]) -> Result<String, String> {
        let messages: Vec<Value> = messages.iter().map(|m| json!({ "role": m.role, "content": m.content })).collect();
        crate::web::complete(system, &Value::Array(messages).to_string())
    }
}

/// The page's assembler. Returns hex machine code, as the host bridge does.
pub struct JsToolchain;

impl Toolchain for JsToolchain {
    fn assemble(&mut self, source: &str) -> Result<Vec<u8>, String> {
        let hex = crate::web::assemble(source)?;
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("zz"), 16).map_err(|_| String::from("bad hex")))
            .collect()
    }
}
