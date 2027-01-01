//! gen's formulas on a computer: what the device makes of a small model's
//! Python (kernel/src/formula.rs). One JSON object per line in, one out:
//!
//! - `{"source": "def ...", "args": {...}}`: a new formula and its first call
//! - with `"inputs"` too: the formula as a Store or a bundle keeps it
//! - `{"program": {...}}`: only compile a program, as `tools/pcc.py` prints it
//!
//! `certain` is false when gen gives it a random number or today's date.
//! `tools/formula_check.py` and `tools/registry.py` use it.

use std::io::BufRead;

use gen_verify::cell_program::{Expr, Field, Op, Program};
use gen_verify::formula::{Formula, Given, Input};
use serde_json::{json, Value};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn expr(v: &Value) -> Expr {
    let e = |i: usize| expr(&v[i]);
    let op = match v[0].as_str().unwrap() {
        "lit" => return Expr::lit(v[1].as_i64().unwrap()),
        "arg" => return Expr::arg(v[1].as_u64().unwrap() as usize),
        "idx" => return Expr::idx(),
        "ite" => return Expr::raw_ite(e(1), e(2), e(3)),
        "add" => Op::Add,
        "sub" => Op::Sub,
        "mul" => Op::Mul,
        "div" => Op::Div,
        "mod" => Op::Mod,
        "lt" => Op::Lt,
        "eq" => Op::Eq,
        other => panic!("{other}"),
    };
    Expr::raw(op, e(1), e(2))
}

fn program(v: &Value) -> Program {
    let fields = v["fields"].as_array().unwrap().iter().map(|f| {
        let field = match f[1][0].as_str().unwrap() {
            "int" => Field::Int(expr(&f[1][1])),
            _ => Field::List(expr(&f[1][1]), expr(&f[1][2])),
        };
        (f[0].as_str().unwrap().to_string(), field)
    });
    Program {
        params: v["params"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_string()).collect(),
        fields: fields.collect(),
    }
}

fn answer(v: &Value) -> Result<Value, String> {
    if v.get("program").is_some() {
        return Ok(json!({ "code": hex(&program(&v["program"]).compile()?) }));
    }
    let source = v["source"].as_str().ok_or("no source")?;
    let args = v["args"].to_string();
    let f = match v["inputs"].as_array() {
        Some(inputs) => Formula::from_parts(source, inputs.iter().map(Input::from_json).collect::<Option<_>>().ok_or("bad inputs")?)?,
        None => Formula::new(source, &args)?,
    };
    let mut seed = v["seed"].as_u64().unwrap_or(1);
    let mut random = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        seed
    };
    let mut given = Given { random: &mut random, today: v["today"].as_i64().unwrap_or(20_818) };
    let raw_args = f.encode(&args, &mut given).map_err(|e| format!("{e:?}"))?;
    let raw = f.program.run(&raw_args).unwrap_or(String::from("{\"error\":\"OVERFLOW\"}"));
    let result = f.decode(&raw, &args);
    let (spec, program, proof) = f.lean((&raw_args, &raw));
    Ok(json!({
        "inputs": f.inputs.iter().map(Input::to_json).collect::<Vec<_>>(),
        "code": hex(&f.code), "certain": f.certain(), "lines": f.lines(),
        "rawArgs": raw_args, "raw": raw,
        "result": result.as_ref().ok().and_then(|r| serde_json::from_str::<Value>(r).ok()),
        "refused": result.err().map(|e| format!("{e:?}")),
        "spec": spec, "program": program, "proof": proof,
    }))
}

fn main() {
    for line in std::io::stdin().lock().lines() {
        let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
        println!("{}", answer(&v).unwrap_or_else(|e| json!({ "error": e })));
    }
}
