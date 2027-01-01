//! Formulas: how a small model writes a Cell.
//!
//! A model of two billion parameters writes neither AArch64 assembly nor
//! Lean proofs. It does write a few lines of Python, so that is what it is
//! asked for, and gen makes the Cell:
//!
//! ```text
//! def bmi(height_cm, weight_kg):
//!     return {"bmi": round(weight_kg / (height_cm / 100) ** 2, 1)}
//! ```
//!
//! Only a part of Python is understood: assignments, `if`, `return`, and
//! expressions. There is nothing to loop forever, nothing to reach but the
//! arguments, and every number is an exact fraction, never a float. What
//! comes out is a program in the Cell language (`cell_program.rs`), which
//! knows only integers, and how to write its arguments and read its result:
//! decimals, yes or no, and texts are all integers to the Cell.
//!
//! Pure: `verify/` tests it, and `verify/examples/formula.rs` runs it on a
//! computer.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde_json::{json, Map, Value};

use crate::cell_program::{Expr, Field, Op, Program, MAX_NODES};

/// Action names on the screen that shows a formula (generator.rs).
pub const KEEP: &str = "gen_formula_keep";
pub const DROP: &str = "gen_formula_drop";

/// Items of a list argument at most.
const MAX_ITEMS: usize = 16;
/// The most numbers gen adds to the caller's.
const MAX_GIVEN: usize = 40;
/// Decimals of an argument at most.
const MAX_DECIMALS: u32 = 6;
/// Decimals of a result that was not rounded and does not end earlier.
const DECIMALS: u32 = 4;
const MAX_SOURCE: usize = 4000;
/// Parentheses and the like within each other.
const MAX_NESTING: usize = 24;
/// The result of a check the Cell makes: 0 if the calculation has no
/// answer (a division by zero, a name that is not in a table).
const OK: &str = "?ok";

/// What the model is told, at the end of the conversation in which it
/// called the missing Function: what it has read by then, it need not read
/// again.
pub const INSTRUCTIONS: &str = r##"You write one short Python function for a phone: the one that is missing to answer the user. The phone calls it with the arguments given and shows the user what it returns.

Rules:
- Only assignments, if/elif/else and return. No comments, no import, no loops, no f-strings, no roots, no changing list items.
- There are + - * / // % **, comparisons, and/or/not, round(x, digits), min, max, sum, len, abs, pi, lists and dicts.
- random(a, b) is a random whole number from a to b; choice(list) is a random item.
- days(year, month, day) is the number of a day, today() is today's. An argument like "2026-05-04" already is such a number.
- Mind the units: a percent or a rate is out of 100, a height in cm is not in m.
- Return a dict: short English names, values that are numbers, short texts in the user's language, or [... for i in range(n)]. Do not round more than asked.

User: 1泊9000円で3泊、サービス料10%
Write def total(price, nights, fee_percent), called with price=9000, nights=3, fee_percent=10
def total(price, nights, fee_percent):
    return {"total": price * nights * (1 + fee_percent / 100)}

User: heads or tails?
Write def toss(), called with nothing
def toss():
    return {"side": choice(["heads", "tails"])}

User: 1998年5月4日は何曜日
Write def weekday(year, month, day), called with year=1998, month=5, day=4
def weekday(year, month, day):
    names = ["木", "金", "土", "日", "月", "火", "水"]
    return {"weekday": names[days(year, month, day) % 7]}

User: how long from March 3 to May 5, 2026?
Write def length(start, end), called with start="2026-03-03", end="2026-05-05"
def length(start, end):
    return {"days": end - start}"##;

/// Ask again after an attempt at `id`, saying what is wrong with it.
pub fn again(id: &str, args: &str, why: &str) -> String {
    let name = id.rsplit('#').next().unwrap_or(id);
    let args = serde_json::from_str::<Map<String, Value>>(args).unwrap_or_default();
    let names: Vec<&str> = args.keys().map(String::as_str).collect();
    format!("{why}. Write the whole function again, starting with: def {name}({}):", names.join(", "))
}

/// Ask for the Function `id`, missing for `args` and the user's `intent`.
pub fn request(id: &str, args: &str, intent: &str) -> String {
    let name = id.rsplit('#').next().unwrap_or(id);
    let args = serde_json::from_str::<Map<String, Value>>(args).unwrap_or_default();
    let names: Vec<&str> = args.keys().map(String::as_str).collect();
    let values: Vec<String> = args.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let values = if values.is_empty() { String::from("nothing") } else { values.join(", ") };
    format!("User: {intent}\nWrite def {name}({}), called with {values}", names.join(", "))
}

// ------------------------------------------------------------------ inputs

/// What the Cell is given for one parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A number with so many decimals: 1.5 with one decimal is 15.
    Number(u32),
    Bool,
    /// The text's place in the formula's table.
    Text,
    /// A date, "2026-12-25", as the number of its day, counted from 1970.
    Date,
    /// Up to `MAX_ITEMS` numbers: their count, then each, then the first
    /// again in the places that are left (`Val::List::filled`).
    Numbers(u32),
    /// A random number, from gen, not from the caller.
    Random,
    /// Today, in days since 1970, also from gen.
    Today,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub name: String,
    pub kind: Kind,
}

impl Input {
    pub fn to_json(&self) -> Value {
        let (kind, decimals) = match self.kind {
            Kind::Number(d) => ("number", d),
            Kind::Bool => ("bool", 0),
            Kind::Text => ("text", 0),
            Kind::Date => ("date", 0),
            Kind::Numbers(d) => ("numbers", d),
            Kind::Random => ("random", 0),
            Kind::Today => ("today", 0),
        };
        json!({ "name": self.name, "kind": kind, "decimals": decimals })
    }

    pub fn from_json(v: &Value) -> Option<Input> {
        let decimals = v["decimals"].as_u64().filter(|d| *d <= MAX_DECIMALS as u64)? as u32;
        let kind = match v["kind"].as_str()? {
            "number" => Kind::Number(decimals),
            "bool" => Kind::Bool,
            "text" => Kind::Text,
            "date" => Kind::Date,
            "numbers" => Kind::Numbers(decimals),
            _ => return None,
        };
        Some(Input { name: String::from(v["name"].as_str()?), kind })
    }

    /// How many integers the Cell gets for it.
    fn slots(&self) -> usize {
        if matches!(self.kind, Kind::Numbers(_)) { 1 + MAX_ITEMS } else { 1 }
    }
}

/// A JSON number (or a text that is one) as an integer and its decimals.
fn decimal(v: &Value) -> Option<(i64, u32)> {
    let text = match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().replace(',', ""),
        _ => return None,
    };
    number(&text)
}

fn number(text: &str) -> Option<(i64, u32)> {
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let digits = whole.strip_prefix('-').unwrap_or(whole);
    if digits.is_empty() || !digits.bytes().chain(part.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = part.trim_end_matches('0');
    let n = format!("{whole}{part}").parse().ok()?;
    Some((n, part.len() as u32))
}

/// The number of the day `v` names, if it is a date such as 2026-12-25.
fn date(v: &Value) -> Option<i64> {
    let mut parts = v.as_str()?.trim().split('-').map(|p| {
        (p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse::<i64>().ok()).flatten()
    });
    let (Some(Some(y)), Some(Some(m)), Some(Some(d)), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    let number = |y, m, d| days(&Expr::lit(y), &Expr::lit(m), &Expr::lit(d)).as_lit();
    let (first, next) = (number(y, m, 1)?, if m == 12 { number(y + 1, 1, 1)? } else { number(y, m + 1, 1)? });
    (y >= 1000 && (1..=12).contains(&m) && d >= 1 && d <= next - first).then_some(first + d - 1)
}

fn ten(power: u32) -> i64 {
    10i64.pow(power)
}

/// What kind of argument `v` is.
fn kind_of(name: &str, v: &Value) -> Result<Kind, String> {
    let fine = |d: u32| if d <= MAX_DECIMALS { Ok(d) } else { Err(format!("{name} has too many decimals")) };
    match v {
        Value::Bool(_) => Ok(Kind::Bool),
        Value::Array(items) => {
            let mut most = 0;
            for item in items {
                let (_, d) = decimal(item).ok_or(format!("{name} is not a list of numbers"))?;
                most = most.max(fine(d)?);
            }
            Ok(Kind::Numbers(most))
        }
        _ => match decimal(v) {
            Some((_, d)) => Ok(Kind::Number(fine(d)?)),
            None if date(v).is_some() => Ok(Kind::Date),
            None if v.is_string() => Ok(Kind::Text),
            None => Err(format!("{name} is neither a number nor a text")),
        },
    }
}

// ---------------------------------------------------------------- the parts

/// What gen knows and the caller does not say.
pub struct Given<'a> {
    pub random: &'a mut dyn FnMut() -> u64,
    /// Days since 1970, where the user is.
    pub today: i64,
}

/// How to read a field of the Cell's result.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
    Number(u32),
    Bool,
    Text,
    Numbers(u32),
    Texts,
}

/// A formula, made into a Cell.
#[derive(Clone, Debug)]
pub struct Formula {
    pub source: String,
    /// From the caller, in the order of the `def`.
    pub inputs: Vec<Input>,
    /// What gen adds behind them.
    given: Vec<Input>,
    outputs: Vec<(String, Shape)>,
    texts: Vec<String>,
    pub program: Program,
    pub code: Vec<u8>,
}

/// Why a call cannot be made, or has no answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// An argument does not fit the Cell as it was made (more decimals than
    /// before, say): `fitted` makes one it fits.
    OtherShape,
    Argument(String),
    Answer(&'static str),
}

/// Is there no other way to write it that would work? Asked again, a small
/// model writes something else that runs and is wrong (simple interest for
/// compound interest), so gen gives up instead.
pub fn hopeless(error: &str) -> bool {
    error.starts_with("not possible here")
}

/// A model's reply without what is not the function: code fences and talk.
pub fn source_of(reply: &str) -> Option<String> {
    let from = reply.lines().position(|l| l.starts_with("def "))?;
    let lines: Vec<&str> = reply
        .lines()
        .skip(from)
        .enumerate()
        .take_while(|(i, l)| *i == 0 || l.trim().is_empty() || l.starts_with([' ', '\t']))
        .map(|(_, l)| l.trim_end())
        .filter(|l| !l.is_empty())
        .collect();
    Some(lines.join("\n"))
}

impl Formula {
    /// Make a Cell of `source` for a call with `args` (a JSON object). What
    /// is wrong comes back in words for the model.
    pub fn new(source: &str, args: &str) -> Result<Formula, String> {
        let def = parse(source)?;
        let args: Value = serde_json::from_str(args).map_err(|e| e.to_string())?;
        let mut inputs = Vec::new();
        for name in &def.params {
            let v = args.get(name).ok_or(format!("the call has no argument {name}"))?;
            inputs.push(Input { name: name.clone(), kind: kind_of(name, v)? });
        }
        Formula::build(source, &def, inputs)
    }

    /// The same formula from its parts, as the Store and a registry keep
    /// them: the code is made again, not believed.
    pub fn from_parts(source: &str, inputs: Vec<Input>) -> Result<Formula, String> {
        let def = parse(source)?;
        if def.params.len() != inputs.len() || def.params.iter().zip(&inputs).any(|(p, i)| *p != i.name) {
            return Err(String::from("the inputs are not the parameters"));
        }
        Formula::build(source, &def, inputs)
    }

    /// The same formula, made to take `args` too.
    pub fn fitted(&self, args: &str) -> Result<Formula, String> {
        let other = Formula::new(&self.source, args)?;
        let inputs = self.inputs.iter().zip(other.inputs).map(|(a, b)| Input {
            name: a.name.clone(),
            kind: match (&a.kind, b.kind) {
                (Kind::Number(a), Kind::Number(b)) => Kind::Number(b.max(*a)),
                (Kind::Numbers(a), Kind::Numbers(b)) => Kind::Numbers(b.max(*a)),
                (_, b) => b,
            },
        });
        Formula::from_parts(&self.source, inputs.collect())
    }

    /// As the Store and a bundle keep it.
    pub fn to_json(&self) -> Value {
        json!({ "source": self.source, "inputs": self.inputs.iter().map(Input::to_json).collect::<Vec<_>>() })
    }

    pub fn from_json(v: &Value) -> Result<Formula, String> {
        let inputs = v["inputs"].as_array().ok_or("the formula has no inputs")?;
        let inputs = inputs.iter().map(Input::from_json).collect::<Option<Vec<_>>>().ok_or("bad inputs")?;
        Formula::from_parts(v["source"].as_str().ok_or("the formula has no source")?, inputs)
    }

    /// The arguments as a model reads them: `(price: number, from: string)`.
    pub fn signature(&self) -> String {
        let params: Vec<String> = self.inputs.iter().map(|i| {
            let kind = match i.kind {
                Kind::Number(_) => "number",
                Kind::Bool => "boolean",
                Kind::Numbers(_) => "[number]",
                Kind::Date => "string (YYYY-MM-DD)",
                _ => "string",
            };
            format!("{}: {kind}", i.name)
        }).collect();
        format!("({})", params.join(", "))
    }

    /// What it gives back, for the list of Functions.
    pub fn instructions(&self) -> String {
        let results: Vec<String> = self.outputs.iter().map(|(name, shape)| {
            let shape = match shape {
                Shape::Number(_) => "number",
                Shape::Bool => "boolean",
                Shape::Text => "string",
                Shape::Numbers(_) => "[number]",
                Shape::Texts => "[string]",
            };
            format!("\"{name}\": {shape}")
        }).collect();
        format!("A formula. Result: {{{}}}.", results.join(", "))
    }

    /// Arguments the result does not depend on: often a step the model left
    /// out.
    pub fn unused(&self) -> Vec<String> {
        let mut at = 0;
        let mut out = Vec::new();
        for input in &self.inputs {
            if !(at..at + input.slots()).any(|k| self.program.uses(k)) {
                out.push(input.name.clone());
            }
            at += input.slots();
        }
        out
    }

    /// Does it always give the same result for the same arguments?
    pub fn certain(&self) -> bool {
        self.given.is_empty()
    }

    fn build(source: &str, def: &Def, inputs: Vec<Input>) -> Result<Formula, String> {
        let mut maker = Maker { given: Vec::new(), texts: Vec::new(), first_given: 0, in_list: false, each: MAX_ITEMS, drawn: false };
        let mut env = BTreeMap::new();
        let mut at = 0;
        for input in &inputs {
            let value = match input.kind {
                Kind::Number(d) => Num { n: Expr::arg(at), d: Expr::lit(ten(d)), yes_no: false }.into(),
                Kind::Bool => Num { n: Expr::arg(at), d: one(), yes_no: true }.into(),
                Kind::Text => Val::Text(Expr::arg(at)),
                Kind::Date => Num::whole(Expr::arg(at)).into(),
                Kind::Numbers(d) => {
                    let item = (0..MAX_ITEMS).rev().fold(Expr::lit(0), |rest, i| {
                        Expr::ite(Expr::binary(Op::Eq, Expr::idx(), Expr::lit(i as i64)), Expr::arg(at + 1 + i), rest)
                    });
                    let item = Num { n: item, d: Expr::lit(ten(d)), yes_no: false };
                    Val::List { len: Expr::arg(at), most: Some(MAX_ITEMS), filled: true, item: Box::new(item.into()) }
                }
                Kind::Random | Kind::Today => return Err(String::from("only gen gives these")),
            };
            env.insert(input.name.clone(), Known { value, ok: None });
            at += input.slots();
        }
        maker.first_given = at;
        let returned = maker.block(&def.body, env)?.ok_or("the function does not return anything on some way through it")?;
        let (program, outputs) = maker.outputs(returned, &inputs)?;
        if !inputs.is_empty() && !(0..program.params.len()).any(|k| program.uses(k)) {
            return Err(String::from("calculate with the arguments: do not write the answer of this one call"));
        }
        let code = program.compile()?;
        Ok(Formula {
            source: String::from(source),
            inputs,
            given: maker.given,
            outputs,
            texts: maker.texts,
            program,
            code,
        })
    }

    /// The integers the Cell gets for `args`.
    pub fn encode(&self, args: &str, given: &mut Given) -> Result<Vec<i64>, Refused> {
        let args: Value = serde_json::from_str(args).map_err(|e| Refused::Argument(e.to_string()))?;
        let mut out: Vec<i64> = Vec::new();
        let scaled = |v: &Value, decimals: u32| -> Result<i64, Refused> {
            let (n, d) = decimal(v).ok_or(Refused::OtherShape)?;
            let more = decimals.checked_sub(d).ok_or(Refused::OtherShape)?;
            n.checked_mul(ten(more)).ok_or(Refused::Answer(TOO_LARGE))
        };
        let mut seen: Vec<(&str, i64)> = Vec::new();
        for input in &self.inputs {
            let v = args.get(&input.name).ok_or_else(|| Refused::Argument(format!("the argument {} is missing", input.name)))?;
            match input.kind {
                Kind::Number(d) => out.push(scaled(v, d)?),
                Kind::Date => out.push(date(v).ok_or(Refused::OtherShape)?),
                Kind::Bool => out.push(v.as_bool().ok_or(Refused::OtherShape)? as i64),
                Kind::Text => {
                    let text = v.as_str().ok_or(Refused::OtherShape)?;
                    let known = self.texts.iter().position(|t| same_text(t, text)).map(|i| i as i64);
                    let known = known.or_else(|| seen.iter().find(|(t, _)| same_text(t, text)).map(|(_, n)| *n));
                    // A text the formula does not name is told by whose it is.
                    let n = known.unwrap_or(-1 - seen.len() as i64);
                    seen.push((text, n));
                    out.push(n);
                }
                Kind::Numbers(d) => {
                    let items = v.as_array().ok_or(Refused::OtherShape)?;
                    if items.len() > MAX_ITEMS {
                        return Err(Refused::Argument(format!("{} has more than {MAX_ITEMS} numbers", input.name)));
                    }
                    out.push(items.len() as i64);
                    for i in 0..MAX_ITEMS {
                        out.push(items.get(i).or(items.first()).map_or(Ok(0), |v| scaled(v, d))?);
                    }
                }
                Kind::Random | Kind::Today => {}
            }
        }
        for input in &self.given {
            out.push(match input.kind {
                Kind::Today => given.today,
                // Small enough that no step of a fair choice overflows.
                _ => ((given.random)() >> 11) as i64,
            });
        }
        Ok(out)
    }

    /// What the caller gets for what the Cell wrote.
    pub fn decode(&self, raw: &str, args: &str) -> Result<String, Refused> {
        let raw: Value = serde_json::from_str(raw).map_err(|_| Refused::Answer("the Cell's result is not JSON"))?;
        match raw["error"].as_str() {
            Some("OVERFLOW") => return Err(Refused::Answer(TOO_LARGE)),
            Some(_) => return Err(Refused::Answer("the result is too long")),
            None => {}
        }
        if raw[OK] == 0 {
            return Err(Refused::Answer("there is no answer for these values (a division by zero, or a word the formula does not know)"));
        }
        let args: Value = serde_json::from_str(args).unwrap_or(Value::Null);
        let text = |v: &Value| -> Value {
            let n = v.as_i64().unwrap_or(0);
            match usize::try_from(n) {
                Ok(i) => self.texts.get(i).map_or(Value::Null, |t| json!(t)),
                Err(_) => {
                    let mut texts = self.inputs.iter().filter(|i| i.kind == Kind::Text);
                    texts.nth((-1 - n) as usize).map_or(Value::Null, |i| args[&i.name].clone())
                }
            }
        };
        let list = |v: &Value, each: &dyn Fn(&Value) -> Value| Value::Array(v.as_array().into_iter().flatten().map(each).collect());
        let mut out = Map::new();
        for (name, shape) in &self.outputs {
            if raw.get(present(name)).is_some_and(|p| p == 0) {
                continue;
            }
            let v = &raw[name.as_str()];
            out.insert(name.clone(), match shape {
                Shape::Number(d) => written(v, *d),
                Shape::Bool => json!(v != 0),
                Shape::Text => text(v),
                Shape::Numbers(d) => list(v, &|v| written(v, *d)),
                Shape::Texts => list(v, &text),
            });
        }
        Ok(Value::Object(out).to_string())
    }

    /// Does the caller give it anything to calculate with? A coin has
    /// nothing to check; a tip has.
    pub fn takes_arguments(&self) -> bool {
        !self.inputs.is_empty()
    }

    /// The formula for people: its lines without Python's frame.
    pub fn lines(&self) -> Vec<String> {
        self.source.lines().skip(1).filter(|l| !l.trim_start().starts_with('#')).map(for_people)
            // `return {"bmi": bmi}` says nothing new.
            .filter(|l| l.split_once(" = ").is_none_or(|(a, b)| a.trim() != b.trim()))
            .collect()
    }

    /// For Lean, when one is at hand: the spec as tools/pcc.py takes it (the
    /// result in ordinary arithmetic, and `raw`, a call that was made), the
    /// program, and its proof. It proves that the Cell calculates what this
    /// module made of the source, not that the source is what the user meant.
    pub fn lean(&self, raw: (&[i64], &str)) -> (Value, String, String) {
        let params = &self.program.params;
        let args: Map<String, Value> = params.iter().zip(raw.0).map(|(p, v)| (p.clone(), json!(v))).collect();
        let spec = json!({
            "title": self.source.lines().next().unwrap_or(""),
            "params": params, "pre": "True", "post": self.program.lean_post(),
            "examples": [{ "args": args, "result": serde_json::from_str::<Value>(raw.1).unwrap_or(Value::Null) }],
        });
        let blanks = " _".repeat(params.len() + 1);
        let proof = if params.is_empty() {
            String::from("theorem cell_correct : Gen.Dyn.Spec.spec cell := ⟨rfl, fun _ => rfl⟩")
        } else {
            format!("theorem cell_correct : Gen.Dyn.Spec.spec cell := ⟨rfl, fun{blanks} => rfl⟩")
        };
        (spec, self.program.lean(), proof)
    }
}

const TOO_LARGE: &str = "the numbers are too large for this calculation";

fn present(name: &str) -> String {
    format!("?{name}")
}

fn same_text(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// `n` with the point `decimals` from its end, as JSON.
fn written(v: &Value, decimals: u32) -> Value {
    let n = v.as_i64().unwrap_or(0);
    let digits = format!("{:0>width$}", n.unsigned_abs(), width = decimals as usize + 1);
    let (whole, part) = digits.split_at(digits.len() - decimals as usize);
    let part = part.trim_end_matches('0');
    let sign = if n < 0 { "-" } else { "" };
    let text = if part.is_empty() { format!("{sign}{whole}") } else { format!("{sign}{whole}.{part}") };
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

fn for_people(line: &str) -> String {
    let indent = line.len() - line.trim_start().len();
    let mut line = line.trim().to_string();
    if let Some(rest) = line.strip_prefix("return ") {
        let inner = rest.strip_prefix('{').and_then(|r| r.strip_suffix('}'));
        line = match inner {
            // {"a": x, "b": y}: a = x, b = y
            Some(inner) if !inner.contains('{') => {
                let mut out = String::new();
                let mut parts = inner.split('"');
                out.push_str(parts.next().unwrap_or(""));
                let parts: Vec<&str> = parts.collect();
                for (i, part) in parts.iter().enumerate() {
                    match (i % 2, part.strip_prefix(':')) {
                        (1, Some(value)) => out.push_str(&format!(" ={value}")),
                        (0, _) if parts.get(i + 1).is_some_and(|p| p.starts_with(':')) => out.push_str(part),
                        (0, _) => out.push_str(&format!("\"{part}\"")),
                        _ => out.push_str(part),
                    }
                }
                out
            }
            _ => format!("= {rest}"),
        };
    }
    for (from, to) in [("**2", "²"), ("** 2", "²"), (" ²", "²"), ("**3", "³"), ("** 3", "³"), (" ³", "³"), ("**", "^"), (" * ", " × "), ("*", "×"), ("//", "÷"), (" / ", " ÷ "), ("/", "÷")] {
        line = line.replace(from, to);
    }
    format!("{}{line}", "  ".repeat(indent.div_ceil(4)))
}

// -------------------------------------------------------------------- reading

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Name(String),
    Number(String),
    Text(String),
    Sign(&'static str),
    Line,
    Indent,
    Dedent,
    End,
}

const SIGNS: [&str; 32] = [
    "**=", "//=", "**", "//", "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", "->", "+", "-", "*", "/", "%", "(", ")", "[", "]",
    "{", "}", ",", ":", "=", "<", ">", ".", ";",
];

fn tokens(source: &str) -> Result<Vec<Token>, String> {
    if source.len() > MAX_SOURCE {
        return Err(String::from("the function is too long"));
    }
    let mut out = Vec::new();
    let mut indents = alloc::vec![0usize];
    let mut open = 0usize;
    for line in source.lines() {
        let body = line.trim_start_matches([' ', '\t']);
        if body.trim().is_empty() || body.starts_with('#') {
            continue;
        }
        if open == 0 {
            let indent = line.len() - body.len();
            if indent > *indents.last().unwrap_or(&0) {
                indents.push(indent);
                out.push(Token::Indent);
            }
            while indent < *indents.last().unwrap_or(&0) {
                indents.pop();
                out.push(Token::Dedent);
            }
        }
        let mut rest = body;
        while let Some(c) = rest.chars().next() {
            if c.is_whitespace() {
                rest = &rest[c.len_utf8()..];
            } else if c == '#' {
                break;
            } else if c == '"' || c == '\'' {
                for quotes in ["\"\"\"", "'''"] {
                    if rest.starts_with(quotes) {
                        return Err(String::from("leave out the docstring"));
                    }
                }
                let end = rest[1..].find(c).ok_or("a text has no end")?;
                let text = &rest[1..1 + end];
                if text.contains('\\') {
                    return Err(String::from("no backslash in a text"));
                }
                out.push(Token::Text(String::from(text)));
                rest = &rest[end + 2..];
            } else if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())) {
                let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '_')).unwrap_or(rest.len());
                out.push(Token::Number(rest[..end].replace('_', "")));
                rest = &rest[end..];
            } else if c.is_alphabetic() || c == '_' {
                let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
                if matches!(&rest[..end], "f" | "r" | "b") && rest[end..].starts_with(['"', '\'']) {
                    return Err(String::from("no f-strings: return each number under its own name instead of inside a text"));
                }
                out.push(Token::Name(String::from(&rest[..end])));
                rest = &rest[end..];
            } else {
                let sign = SIGNS.iter().find(|s| rest.starts_with(**s)).ok_or(format!("{c} is not understood"))?;
                match *sign {
                    "(" | "[" | "{" => open += 1,
                    ")" | "]" | "}" => open = open.saturating_sub(1),
                    _ => {}
                }
                out.push(Token::Sign(sign));
                rest = &rest[sign.len()..];
            }
        }
        if open == 0 {
            out.push(Token::Line);
        }
    }
    out.extend(indents.iter().skip(1).map(|_| Token::Dedent));
    out.push(Token::End);
    Ok(out)
}

#[derive(Clone, Debug)]
enum Ast {
    Number(i64, u32),
    Text(String),
    Bool(bool),
    Nothing,
    Name(String),
    Binary(&'static str, Box<Ast>, Box<Ast>),
    Not(Box<Ast>),
    Minus(Box<Ast>),
    If(Box<Ast>, Box<Ast>, Box<Ast>),
    Call(String, Vec<Ast>),
    /// `value.name(...)`.
    Method(Box<Ast>, String, Vec<Ast>),
    At(Box<Ast>, Box<Ast>),
    List(Vec<Ast>),
    /// `[item for name in list]`.
    Each(Box<Ast>, String, Box<Ast>),
    Table(Vec<(Ast, Ast)>),
}

#[derive(Debug)]
enum Statement {
    Set(String, Ast),
    Return(Ast),
    If(Ast, Vec<Statement>, Vec<Statement>),
}

#[derive(Debug)]
struct Def {
    params: Vec<String>,
    body: Vec<Statement>,
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

fn parse(source: &str) -> Result<Def, String> {
    let mut p = Parser { tokens: tokens(source)?, at: 0, depth: 0 };
    if !p.word("def") {
        return Err(String::from("write one Python function, starting with def"));
    }
    p.name()?;
    p.need("(")?;
    let mut params = Vec::new();
    while !p.sign(")") {
        let name = p.name()?;
        if params.contains(&name) {
            return Err(format!("{name} is there twice"));
        }
        params.push(name);
        if p.sign(":") {
            p.expression()?; // a type
        }
        if p.sign("=") {
            return Err(String::from("no default values"));
        }
        if !p.sign(",") {
            p.need(")")?;
            break;
        }
    }
    if p.sign("->") {
        p.expression()?;
    }
    let body = p.block()?;
    if *p.peek() != Token::End {
        return Err(String::from("only one function, and nothing after it"));
    }
    Ok(Def { params, body })
}

impl Parser {
    fn peek(&self) -> &Token {
        self.tokens.get(self.at).unwrap_or(&Token::End)
    }

    fn next(&mut self) -> Token {
        let t = self.peek().clone();
        self.at += 1;
        t
    }

    fn sign(&mut self, s: &str) -> bool {
        let here = matches!(self.peek(), Token::Sign(t) if *t == s);
        self.at += here as usize;
        here
    }

    fn word(&mut self, w: &str) -> bool {
        let here = matches!(self.peek(), Token::Name(n) if n == w);
        self.at += here as usize;
        here
    }

    fn need(&mut self, s: &str) -> Result<(), String> {
        if self.sign(s) { Ok(()) } else { Err(format!("expected {s}, found {}", self.found())) }
    }

    fn found(&self) -> String {
        match self.peek() {
            Token::Name(n) | Token::Number(n) => n.clone(),
            Token::Text(t) => format!("\"{t}\""),
            Token::Sign(s) => String::from(*s),
            _ => String::from("the end of the line"),
        }
    }

    fn name(&mut self) -> Result<String, String> {
        match self.next() {
            Token::Name(n) => Ok(n),
            _ => {
                self.at -= 1;
                Err(format!("expected a name, found {}", self.found()))
            }
        }
    }

    fn block(&mut self) -> Result<Vec<Statement>, String> {
        self.need(":")?;
        let mut out = Vec::new();
        if *self.peek() != Token::Line {
            self.statement(&mut out)?; // on the same line
            return Ok(out);
        }
        self.at += 1;
        if self.next() != Token::Indent {
            return Err(String::from("the lines after : must be indented"));
        }
        while *self.peek() != Token::Dedent {
            if *self.peek() == Token::End {
                return Err(String::from("the function has no end"));
            }
            self.statement(&mut out)?;
        }
        self.at += 1;
        Ok(out)
    }

    fn statement(&mut self, out: &mut Vec<Statement>) -> Result<(), String> {
        self.deeper()?;
        if self.word("if") {
            self.rest_of_if(out)?;
        } else if self.word("return") {
            let value = self.expression()?;
            out.push(Statement::Return(value));
            self.line()?;
        } else if self.word("import") || self.word("from") {
            return Err(String::from("no import: everything you may use is there already"));
        } else if self.word("for") || self.word("while") {
            return Err(String::from("no loops: use sum, min, max or [... for i in range(n)]"));
        } else {
            self.assignment(out)?;
            self.line()?;
        }
        self.depth -= 1;
        Ok(())
    }

    fn rest_of_if(&mut self, out: &mut Vec<Statement>) -> Result<(), String> {
        self.deeper()?;
        let condition = self.expression()?;
        let yes = self.block()?;
        let mut no = Vec::new();
        if self.word("elif") {
            self.rest_of_if(&mut no)?;
        } else if self.word("else") {
            no = self.block()?;
        }
        out.push(Statement::If(condition, yes, no));
        self.depth -= 1;
        Ok(())
    }

    fn assignment(&mut self, out: &mut Vec<Statement>) -> Result<(), String> {
        let mut names = alloc::vec![self.name()?];
        while self.sign(",") {
            names.push(self.name()?);
        }
        if let [name] = names.as_slice() {
            let changes = [("+=", "+"), ("-=", "-"), ("*=", "*"), ("//=", "//"), ("/=", "/"), ("%=", "%"), ("**=", "**")];
            for (sign, op) in changes {
                if self.sign(sign) {
                    let value = self.expression()?;
                    out.push(Statement::Set(name.clone(), Ast::Binary(op, Box::new(Ast::Name(name.clone())), Box::new(value))));
                    return Ok(());
                }
            }
        }
        if !self.sign("=") {
            return Err(format!("only assignments, if and return: {} {}", names.join(", "), self.found()));
        }
        let first = self.expression()?;
        let values = if let (true, Ast::Call(f, args)) = (names.len() == 2, &first) {
            // h, m = divmod(a, b)
            match (f.as_str(), args.as_slice()) {
                ("divmod", [a, b]) => ["//", "%"].map(|op| Ast::Binary(op, Box::new(a.clone()), Box::new(b.clone()))).to_vec(),
                _ => return Err(format!("{f} gives one value")),
            }
        } else {
            let mut values = alloc::vec![first];
            while self.sign(",") {
                values.push(self.expression()?);
            }
            values
        };
        if names.len() != values.len() {
            return Err(String::from("as many names as values, please"));
        }
        // a, b = b, a: every value is made before any name changes.
        if names.len() == 1 {
            out.extend(names.into_iter().zip(values).map(|(n, v)| Statement::Set(n, v)));
        } else {
            out.extend(values.into_iter().enumerate().map(|(i, v)| Statement::Set(format!("={i}"), v)));
            out.extend(names.into_iter().enumerate().map(|(i, n)| Statement::Set(n, Ast::Name(format!("={i}")))));
        }
        Ok(())
    }

    fn line(&mut self) -> Result<(), String> {
        self.sign(";");
        if *self.peek() == Token::Line {
            self.at += 1;
            return Ok(());
        }
        Err(format!("{} is not understood here", self.found()))
    }

    fn deeper(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_NESTING { Err(String::from("too deeply nested")) } else { Ok(()) }
    }

    fn expression(&mut self) -> Result<Ast, String> {
        self.deeper()?;
        let value = self.either()?;
        let out = if self.word("if") {
            let condition = self.either()?;
            if !self.word("else") {
                return Err(String::from("an if inside a line needs its else"));
            }
            Ast::If(Box::new(condition), Box::new(value), Box::new(self.expression()?))
        } else {
            value
        };
        self.depth -= 1;
        Ok(out)
    }

    fn either(&mut self) -> Result<Ast, String> {
        let mut a = self.both()?;
        while self.word("or") {
            a = Ast::Binary("or", Box::new(a), Box::new(self.both()?));
        }
        Ok(a)
    }

    fn both(&mut self) -> Result<Ast, String> {
        let mut a = self.negated()?;
        while self.word("and") {
            a = Ast::Binary("and", Box::new(a), Box::new(self.negated()?));
        }
        Ok(a)
    }

    fn negated(&mut self) -> Result<Ast, String> {
        if self.word("not") {
            self.deeper()?;
            let a = self.negated()?;
            self.depth -= 1;
            return Ok(Ast::Not(Box::new(a)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Ast, String> {
        let first = self.sum()?;
        let mut left = first.clone();
        let mut all: Option<Ast> = None;
        loop {
            let op = if self.word("in") {
                "in"
            } else if self.word("not") {
                if !self.word("in") {
                    return Err(String::from("not is not understood here"));
                }
                "not in"
            } else if let Some(op) = ["==", "!=", "<=", ">=", "<", ">"].into_iter().find(|s| self.sign(s)) {
                op
            } else {
                return Ok(all.unwrap_or(first));
            };
            let right = self.sum()?;
            let this = Ast::Binary(op, Box::new(left), Box::new(right.clone()));
            left = right;
            all = Some(match all {
                Some(before) => Ast::Binary("and", Box::new(before), Box::new(this)),
                None => this,
            });
        }
    }

    fn sum(&mut self) -> Result<Ast, String> {
        let mut a = self.product()?;
        while let Some(op) = ["+", "-"].into_iter().find(|s| self.sign(s)) {
            a = Ast::Binary(op, Box::new(a), Box::new(self.product()?));
        }
        Ok(a)
    }

    fn product(&mut self) -> Result<Ast, String> {
        let mut a = self.signed()?;
        while let Some(op) = ["*", "//", "/", "%"].into_iter().find(|s| self.sign(s)) {
            a = Ast::Binary(op, Box::new(a), Box::new(self.signed()?));
        }
        Ok(a)
    }

    fn signed(&mut self) -> Result<Ast, String> {
        self.deeper()?;
        let out = if self.sign("-") {
            Ast::Minus(Box::new(self.signed()?))
        } else if self.sign("+") {
            self.signed()?
        } else {
            let base = self.postfix()?;
            if self.sign("**") { Ast::Binary("**", Box::new(base), Box::new(self.signed()?)) } else { base }
        };
        self.depth -= 1;
        Ok(out)
    }

    fn postfix(&mut self) -> Result<Ast, String> {
        let mut a = self.atom()?;
        loop {
            if self.sign("[") {
                let i = self.expression()?;
                self.need("]")?;
                a = Ast::At(Box::new(a), Box::new(i));
            } else if self.sign(".") {
                let name = self.name()?;
                let module = matches!(&a, Ast::Name(n) if matches!(n.as_str(), "math" | "random"));
                if !self.sign("(") {
                    if name == "days" {
                        // (end - start).days: a difference of dates is one.
                        continue;
                    }
                    if !module {
                        return Err(format!(".{name} is not understood"));
                    }
                    a = Ast::Name(name); // math.pi
                    continue;
                }
                let args = self.list(")")?;
                a = if module { Ast::Call(name, args) } else { Ast::Method(Box::new(a), name, args) };
            } else if let Ast::Name(name) = &a
                && self.sign("(")
            {
                a = Ast::Call(name.clone(), self.list(")")?);
            } else {
                return Ok(a);
            }
        }
    }

    /// Expressions up to `end`; `f(x for ...)` is `f([x for ...])`.
    fn list(&mut self, end: &str) -> Result<Vec<Ast>, String> {
        let mut out = Vec::new();
        while !self.sign(end) {
            let item = self.expression()?;
            if out.is_empty() && self.word("for") {
                let name = self.name()?;
                if !self.word("in") {
                    return Err(format!("expected in, found {}", self.found()));
                }
                let list = self.either()?;
                if self.word("if") || self.word("for") {
                    return Err(String::from("only [... for x in list], without if or a second for"));
                }
                self.need(end)?;
                return Ok(alloc::vec![Ast::Each(Box::new(item), name, Box::new(list))]);
            }
            if self.sign("=") {
                return Err(String::from("no named arguments"));
            }
            out.push(item);
            if !self.sign(",") {
                self.need(end)?;
                break;
            }
        }
        Ok(out)
    }

    fn atom(&mut self) -> Result<Ast, String> {
        match self.next() {
            Token::Number(n) => {
                let (n, d) = number(n.trim_end_matches('.').strip_prefix('.').map(|p| format!("0.{p}")).as_deref().unwrap_or(n.trim_end_matches('.')))
                    .filter(|(_, d)| *d <= 12)
                    .ok_or(format!("the number {n} is not understood"))?;
                Ok(Ast::Number(n, d))
            }
            Token::Text(t) => Ok(Ast::Text(t)),
            Token::Name(n) => Ok(match n.as_str() {
                "True" | "true" => Ast::Bool(true),
                "False" | "false" => Ast::Bool(false),
                "None" => Ast::Nothing,
                "lambda" | "def" | "class" | "print" => return Err(format!("no {n}")),
                _ => Ast::Name(n),
            }),
            Token::Sign("(") => {
                let mut items = self.list(")")?;
                if items.len() == 1 && !matches!(items[0], Ast::Each(..)) { Ok(items.remove(0)) } else { Ok(Ast::List(items)) }
            }
            Token::Sign("[") => {
                let mut items = self.list("]")?;
                if matches!(items.as_slice(), [Ast::Each(..)]) { Ok(items.remove(0)) } else { Ok(Ast::List(items)) }
            }
            Token::Sign("{") => {
                let mut items = Vec::new();
                while !self.sign("}") {
                    let key = self.expression()?;
                    self.need(":")?;
                    items.push((key, self.expression()?));
                    if !self.sign(",") {
                        self.need("}")?;
                        break;
                    }
                }
                Ok(Ast::Table(items))
            }
            _ => {
                self.at -= 1;
                Err(format!("expected a value, found {}", self.found()))
            }
        }
    }
}

// --------------------------------------------------------------- calculating

/// The fraction n / d, with d above 0.
#[derive(Clone, Debug)]
struct Num {
    n: Expr,
    d: Expr,
    yes_no: bool,
}

#[derive(Clone, Debug)]
enum Val {
    Num(Num),
    /// Its place in the table of texts.
    Text(Expr),
    /// `filled`: behind its end, up to `most`, its items repeat.
    List { len: Expr, most: Option<usize>, filled: bool, item: Box<Val> },
    Table(Vec<(Val, Val)>),
    Nothing,
}

impl From<Num> for Val {
    fn from(n: Num) -> Val {
        Val::Num(n)
    }
}

/// A value, and when it is one: `ok` is 0 if something on the way there
/// had no answer.
#[derive(Clone, Debug)]
struct Known {
    value: Val,
    ok: Option<Expr>,
}

type Env = BTreeMap<String, Known>;

struct Maker {
    given: Vec<Input>,
    texts: Vec<String>,
    first_given: usize,
    in_list: bool,
    /// In a list, random numbers are given for so many items.
    each: usize,
    /// Were they?
    drawn: bool,
}

fn one() -> Expr {
    Expr::lit(1)
}

fn add(a: &Expr, b: &Expr) -> Expr {
    Expr::binary(Op::Add, a.clone(), b.clone())
}

fn sub(a: &Expr, b: &Expr) -> Expr {
    Expr::binary(Op::Sub, a.clone(), b.clone())
}

fn mul(a: &Expr, b: &Expr) -> Expr {
    Expr::binary(Op::Mul, a.clone(), b.clone())
}

fn div(a: &Expr, b: &Expr) -> Expr {
    Expr::binary(Op::Div, a.clone(), b.clone())
}

fn less(a: &Expr, b: &Expr) -> Expr {
    Expr::binary(Op::Lt, a.clone(), b.clone())
}

fn same(a: &Expr, b: &Expr) -> Expr {
    Expr::binary(Op::Eq, a.clone(), b.clone())
}

fn not(a: &Expr) -> Expr {
    Expr::ite(a.clone(), Expr::lit(0), one())
}

fn and(a: &Expr, b: &Expr) -> Expr {
    Expr::ite(a.clone(), b.clone(), Expr::lit(0))
}

fn both_ok(a: &Option<Expr>, b: &Option<Expr>) -> Option<Expr> {
    match (a, b) {
        (Some(a), Some(b)) if a == b => Some(a.clone()),
        (Some(a), Some(b)) => Some(and(a, b)),
        (a, b) => a.clone().or(b.clone()),
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl Num {
    fn whole(n: Expr) -> Num {
        Num { n, d: one(), yes_no: false }
    }

    fn yes_no(n: Expr) -> Num {
        Num { n, d: one(), yes_no: true }
    }

    fn fraction(n: Expr, d: Expr) -> Num {
        let mut num = Num { n, d, yes_no: false };
        // Cancel what both are multiples of: it keeps 64 bits enough.
        if let Some(d) = num.d.as_lit() {
            let factor = match num.n.node() {
                crate::cell_program::Node::Lit(n) => Some((None, *n)),
                crate::cell_program::Node::Binary(Op::Mul, x, f) => f.as_lit().map(|f| (Some(x.clone()), f)),
                _ => None,
            };
            if let Some((x, f)) = factor
                && let g @ 2.. = gcd(d, f.checked_abs().unwrap_or(1))
            {
                num.n = match x {
                    Some(x) => mul(&x, &Expr::lit(f / g)),
                    None => Expr::lit(f / g),
                };
                num.d = Expr::lit(d / g);
            }
        }
        num
    }

    fn floor(&self) -> Expr {
        div(&self.n, &self.d)
    }

    /// Rounded half up at `decimals`, as that many more digits.
    fn rounded(&self, decimals: u32) -> Expr {
        let up = mul(&self.n, &Expr::lit(ten(decimals)));
        match self.d.as_lit() {
            Some(1) => up,
            Some(d) if d % 2 == 0 => div(&add(&up, &Expr::lit(d / 2)), &self.d),
            _ => div(&add(&mul(&up, &Expr::lit(2)), &self.d), &mul(&self.d, &Expr::lit(2))),
        }
    }

    /// The decimals that say it exactly, if its denominator is known.
    fn decimals(&self) -> Option<u32> {
        let d = self.d.as_lit()?;
        (0..=MAX_DECIMALS).find(|k| ten(*k) % d == 0)
    }

    fn minus(&self) -> Num {
        Num { n: mul(&self.n, &Expr::lit(-1)), d: self.d.clone(), yes_no: false }
    }

    /// Both over the same denominator: (a, b, d).
    fn shared(&self, other: &Num) -> (Expr, Expr, Expr) {
        if self.d == other.d {
            return (self.n.clone(), other.n.clone(), self.d.clone());
        }
        if let (Some(a), Some(b)) = (self.d.as_lit(), other.d.as_lit())
            && let Some(common) = (a / gcd(a, b)).checked_mul(b)
        {
            return (mul(&self.n, &Expr::lit(common / a)), mul(&other.n, &Expr::lit(common / b)), Expr::lit(common));
        }
        (mul(&self.n, &other.d), mul(&other.n, &self.d), mul(&self.d, &other.d))
    }

    fn plus(&self, other: &Num) -> Num {
        let (a, b, d) = self.shared(other);
        Num::fraction(add(&a, &b), d)
    }

    fn less(&self, other: &Num) -> Expr {
        let (a, b, _) = self.shared(other);
        less(&a, &b)
    }

    fn times(&self, other: &Num) -> Num {
        Num::fraction(mul(&self.n, &other.n), mul(&self.d, &other.d))
    }

    /// 1 / self, and when there is one.
    fn inverse(&self) -> (Num, Option<Expr>) {
        match self.n.as_lit() {
            Some(0) => (Num::whole(Expr::lit(0)), Some(Expr::lit(0))),
            Some(n) if n < 0 => (Num::fraction(mul(&self.d, &Expr::lit(-1)), Expr::lit(n.saturating_neg())), None),
            Some(_) => (Num::fraction(self.d.clone(), self.n.clone()), None),
            None => {
                let negative = less(&self.n, &Expr::lit(0));
                let minus = |e: &Expr| mul(e, &Expr::lit(-1));
                // 1 in place of 0: the answer is not used then.
                let zero = same(&self.n, &Expr::lit(0));
                let d = Expr::ite(negative.clone(), minus(&self.n), self.n.clone());
                let n = Expr::ite(negative, minus(&self.d), self.d.clone());
                (Num::fraction(n, d), Some(not(&zero)))
            }
        }
    }
}

impl Val {
    fn at(&self, index: &Expr) -> Val {
        match self {
            Val::Num(n) => Val::Num(Num { n: n.n.at(index), d: n.d.at(index), yes_no: n.yes_no }),
            Val::Text(t) => Val::Text(t.at(index)),
            other => other.clone(),
        }
    }

    fn what(&self) -> &'static str {
        match self {
            Val::Num(_) => "a number",
            Val::Text(_) => "a text",
            Val::List { .. } => "a list",
            Val::Table(_) => "a table",
            Val::Nothing => "None",
        }
    }

    fn size(&self) -> u32 {
        match self {
            Val::Num(n) => n.n.size().saturating_add(n.d.size()),
            Val::Text(t) => t.size(),
            Val::List { len, item, .. } => len.size().saturating_add(item.size()),
            Val::Table(items) => items.iter().fold(0, |n, (k, v)| n.saturating_add(k.size()).saturating_add(v.size())),
            Val::Nothing => 0,
        }
    }
}

/// What a function returns: names, values, and whether each is there.
type Returned = (Vec<(String, Val, Option<Expr>)>, Option<Expr>);

impl Maker {
    /// Everything from `body` on; `None` if it ends without a return.
    fn block(&mut self, body: &[Statement], env: Env) -> Result<Option<Returned>, String> {
        let refs: Vec<&Statement> = body.iter().collect();
        self.run(&refs, env, &mut 0)
    }

    fn run(&mut self, body: &[&Statement], mut env: Env, steps: &mut usize) -> Result<Option<Returned>, String> {
        for (i, statement) in body.iter().enumerate() {
            *steps += 1;
            if *steps > 500 {
                return Err(String::from("too many ways through the function: use fewer ifs"));
            }
            match statement {
                Statement::Set(name, value) => {
                    let value = self.known(value, &env)?;
                    env.insert(name.clone(), value);
                }
                Statement::Return(value) => {
                    let known = self.known(value, &env)?;
                    return self.returned(known).map(Some);
                }
                Statement::If(condition, yes, no) => {
                    let condition = self.known(condition, &env)?;
                    let c = truth(&condition.value)?;
                    // What follows the if belongs to both ways.
                    let after = &body[i + 1..];
                    let mut ways = Vec::new();
                    for first in [yes, no] {
                        let whole: Vec<&Statement> = first.iter().chain(after.iter().copied()).collect();
                        ways.push(self.run(&whole, env.clone(), steps)?);
                    }
                    let (Some(no), Some(yes)) = (ways.pop().flatten(), ways.pop().flatten()) else { return Ok(None) };
                    let (values, ok) = merge(&c, yes, no)?;
                    return Ok(Some((values, both_ok(&condition.ok, &ok))));
                }
            }
        }
        Ok(None)
    }

    fn returned(&mut self, Known { value, ok }: Known) -> Result<Returned, String> {
        let Val::Table(items) = value else {
            return Ok((alloc::vec![(String::from("result"), value, None)], ok));
        };
        let mut out = Vec::new();
        for (key, value) in items {
            let name = match &key {
                Val::Text(t) => t.as_lit().and_then(|i| self.texts.get(i as usize)).cloned(),
                _ => None,
            };
            let name = name.ok_or("the names in the returned dict must be texts")?;
            if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b' ' || b == b'-') || name.is_empty() || name.len() > 40 {
                return Err(format!("name the result \"{name}\" in English letters"));
            }
            if out.iter().any(|(n, _, _)| *n == name) {
                return Err(format!("{name} is returned twice"));
            }
            let there = if matches!(value, Val::Nothing) { Some(Expr::lit(0)) } else { None };
            out.push((name, value, there));
        }
        if out.is_empty() {
            return Err(String::from("return something"));
        }
        Ok((out, ok))
    }

    fn outputs(&mut self, (values, ok): Returned, inputs: &[Input]) -> Result<(Program, Vec<(String, Shape)>), String> {
        let mut fields = Vec::new();
        let mut outputs = Vec::new();
        for (name, value, there) in values {
            let number = |n: &Num| -> (Expr, u32) {
                let d = n.decimals().unwrap_or(DECIMALS);
                (n.rounded(d), d)
            };
            let (field, shape) = match &value {
                Val::Num(n) if n.yes_no => (Field::Int(n.n.clone()), Shape::Bool),
                Val::Num(n) => {
                    let (e, d) = number(n);
                    (Field::Int(e), Shape::Number(d))
                }
                Val::Text(t) => (Field::Int(t.clone()), Shape::Text),
                Val::List { len, item, .. } => match &**item {
                    Val::Num(n) => {
                        let (e, d) = number(n);
                        (Field::List(len.clone(), e), Shape::Numbers(d))
                    }
                    Val::Text(t) => (Field::List(len.clone(), t.clone()), Shape::Texts),
                    other => return Err(format!("{name} is a list of what is not a number or a text, but {}", other.what())),
                },
                Val::Nothing => continue, // never there
                Val::Table(_) => return Err(format!("{name} is a dict: return its parts under their own names")),
            };
            fields.push((name.clone(), field));
            if let Some(there) = there {
                fields.push((present(&name), Field::Int(there)));
            }
            outputs.push((name, shape));
        }
        if let Some(ok) = ok {
            fields.push((String::from(OK), Field::Int(ok)));
        }
        // In the order of a JSON object here, so that Lean reads the same
        // list from an example.
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        let mut params = Vec::new();
        for input in inputs.iter().chain(&self.given) {
            // Names Lean takes as they are, whatever the model called them.
            let plain: String = input.name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(20).collect();
            for _ in 0..input.slots() {
                params.push(format!("x{}_{plain}", params.len()));
            }
        }
        Ok((Program { params, fields }, outputs))
    }

    fn text(&mut self, text: &str) -> Expr {
        let i = self.texts.iter().position(|t| t == text).unwrap_or_else(|| {
            self.texts.push(String::from(text));
            self.texts.len() - 1
        });
        Expr::lit(i as i64)
    }

    fn give(&mut self, kind: Kind) -> Result<Expr, String> {
        if kind == Kind::Today
            && let Some(i) = self.given.iter().position(|g| g.kind == Kind::Today)
        {
            return Ok(Expr::arg(self.first_given + i));
        }
        let name = if kind == Kind::Today { "today" } else { "random" };
        // Each item of a list gets a random number of its own.
        let many = if self.in_list && kind == Kind::Random { self.each } else { 1 };
        if self.given.len() + many > MAX_GIVEN {
            return Err(String::from("too many random numbers"));
        }
        let first = self.first_given + self.given.len();
        self.given.extend((0..many).map(|_| Input { name: String::from(name), kind: kind.clone() }));
        if many == 1 {
            return Ok(Expr::arg(first));
        }
        self.drawn = true;
        Ok((1..many).fold(Expr::arg(first), |rest, i| {
            Expr::ite(Expr::binary(Op::Eq, Expr::idx(), Expr::lit(i as i64)), Expr::arg(first + i), rest)
        }))
    }

    fn known(&mut self, ast: &Ast, env: &Env) -> Result<Known, String> {
        let known = self.value(ast, env)?;
        if known.value.size().saturating_add(known.ok.as_ref().map_or(0, Expr::size)) > MAX_NODES {
            return Err(String::from("the calculation is too long: do it in a simpler way"));
        }
        Ok(known)
    }

    fn value(&mut self, ast: &Ast, env: &Env) -> Result<Known, String> {
        let plain = |value: Val| Ok(Known { value, ok: None });
        match ast {
            Ast::Number(n, d) => plain(Num::fraction(Expr::lit(*n), Expr::lit(ten(*d))).into()),
            Ast::Text(t) => plain(Val::Text(self.text(t))),
            Ast::Bool(b) => plain(Num::yes_no(Expr::lit(*b as i64)).into()),
            Ast::Nothing => plain(Val::Nothing),
            Ast::Name(name) => match env.get(name) {
                Some(known) => Ok(known.clone()),
                None if name == "pi" => plain(Num::fraction(Expr::lit(3_141_592_654), Expr::lit(1_000_000_000)).into()),
                None => Err(format!("{name} is not known")),
            },
            Ast::Not(a) => {
                let a = self.known(a, env)?;
                Ok(Known { value: Num::yes_no(not(&truth(&a.value)?)).into(), ok: a.ok })
            }
            Ast::Minus(a) => {
                let a = self.known(a, env)?;
                Ok(Known { value: num(&a.value)?.minus().into(), ok: a.ok })
            }
            Ast::If(c, a, b) => {
                let (c, a, b) = (self.known(c, env)?, self.known(a, env)?, self.known(b, env)?);
                let t = truth(&c.value)?;
                let ok = merge_ok(&t, &a.ok, &b.ok);
                Ok(Known { value: merge_value(&t, a.value, b.value)?, ok: both_ok(&c.ok, &ok) })
            }
            Ast::Binary(op @ ("and" | "or"), a, b) => {
                let (a, b) = (self.known(a, env)?, self.known(b, env)?);
                let (ta, tb) = (truth(&a.value)?, truth(&b.value)?);
                // The right side counts only if the left does not decide.
                let (value, right) = if *op == "and" {
                    (and(&ta, &tb), merge_ok(&ta, &b.ok, &None))
                } else {
                    (Expr::ite(ta.clone(), one(), tb), merge_ok(&ta, &None, &b.ok))
                };
                Ok(Known { value: Num::yes_no(value).into(), ok: both_ok(&a.ok, &right) })
            }
            Ast::Binary(op, a, b) => {
                let (a, b) = (self.known(a, env)?, self.known(b, env)?);
                let (value, ok) = self.operate(op, a.value, b.value)?;
                Ok(Known { value, ok: both_ok(&both_ok(&a.ok, &b.ok), &ok) })
            }
            Ast::Call(f, args) => {
                let mut ok = None;
                let mut values = Vec::new();
                for a in args {
                    let a = self.known(a, env)?;
                    ok = both_ok(&ok, &a.ok);
                    values.push(a.value);
                }
                let (value, more) = self.call(f, values)?;
                Ok(Known { value, ok: both_ok(&ok, &more) })
            }
            Ast::Method(on, name, args) => {
                let on = self.known(on, env)?;
                match (name.as_str(), args.as_slice(), &on.value) {
                    ("lower" | "upper" | "strip" | "capitalize" | "title", [], Val::Text(_)) => Ok(on), // compared without case
                    ("get", [key], Val::Table(items)) => {
                        let key = self.known(key, env)?;
                        let (value, ok) = lookup(items, &key.value, None)?;
                        Ok(Known { value, ok: both_ok(&both_ok(&on.ok, &key.ok), &ok) })
                    }
                    ("get", [key, other], Val::Table(items)) => {
                        let (key, other) = (self.known(key, env)?, self.known(other, env)?);
                        let (value, ok) = lookup(items, &key.value, Some(other.value))?;
                        Ok(Known { value, ok: both_ok(&both_ok(&on.ok, &key.ok), &both_ok(&other.ok, &ok)) })
                    }
                    _ => Err(format!(".{name}() is not available")),
                }
            }
            Ast::At(on, key) => {
                let (on, key) = (self.known(on, env)?, self.known(key, env)?);
                let (value, ok) = match &on.value {
                    Val::Table(items) => lookup(items, &key.value, None)?,
                    Val::List { len, item, .. } => {
                        let k = num(&key.value)?.floor();
                        let k = Expr::ite(less(&k, &Expr::lit(0)), add(&k, len), k);
                        let inside = and(&not(&less(&k, &Expr::lit(0))), &less(&k, len));
                        let inside = if inside.as_lit() == Some(1) { None } else { Some(inside) };
                        (item.at(&k), inside)
                    }
                    other => return Err(format!("{} has no parts to take (a date, and today(), is one number: subtract one from the other)", other.what())),
                };
                Ok(Known { value, ok: both_ok(&both_ok(&on.ok, &key.ok), &ok) })
            }
            Ast::List(items) => {
                let mut ok = None;
                let mut values = Vec::new();
                for item in items {
                    let item = self.known(item, env)?;
                    ok = both_ok(&ok, &item.ok);
                    values.push(item.value);
                }
                Ok(Known { value: list_of(values)?, ok })
            }
            Ast::Each(item, name, list) => {
                let list = self.known(list, env)?;
                let Val::List { len, most, filled, item: source } = list.value else {
                    return Err(String::from("for needs a list or range(n)"));
                };
                if self.in_list {
                    return Err(String::from("no list of lists"));
                }
                let mut env = env.clone();
                env.insert(name.clone(), Known { value: *source, ok: None });
                self.in_list = true;
                self.each = most.unwrap_or(MAX_ITEMS).clamp(1, MAX_ITEMS);
                self.drawn = false;
                let item = self.known(item, &env);
                self.in_list = false;
                let item = item?;
                // No more items than random numbers, or no answer.
                let (most, enough) = if self.drawn && most.is_none_or(|n| n > MAX_ITEMS) {
                    (Some(MAX_ITEMS), Some(less(&len, &Expr::lit(MAX_ITEMS as i64 + 1))))
                } else {
                    (most, None)
                };
                // A check that is the same for every item is made once.
                let ok = match (item.ok, most) {
                    (Some(ok), _) if !ok.has_idx() => Some(Expr::ite(less(&Expr::lit(0), &len), ok, one())),
                    (Some(ok), Some(most)) => (0..most as i64).fold(None, |all, i| {
                        let i = Expr::lit(i);
                        both_ok(&all, &Some(Expr::ite(less(&i, &len), ok.at(&i), one())))
                    }),
                    (Some(_), None) => return Err(String::from("a division inside the list could be by zero")),
                    (None, _) => None,
                };
                Ok(Known { value: Val::List { len, most, filled, item: Box::new(item.value) }, ok: both_ok(&both_ok(&list.ok, &enough), &ok) })
            }
            Ast::Table(items) => {
                let mut ok = None;
                let mut out = Vec::new();
                for (key, value) in items {
                    let (key, value) = (self.known(key, env)?, self.known(value, env)?);
                    ok = both_ok(&ok, &both_ok(&key.ok, &value.ok));
                    out.push((key.value, value.value));
                }
                Ok(Known { value: Val::Table(out), ok })
            }
        }
    }

    fn operate(&mut self, op: &str, a: Val, b: Val) -> Result<(Val, Option<Expr>), String> {
        if matches!(op, "==" | "!=") {
            let equal = equals(&a, &b)?;
            return Ok((Num::yes_no(if op == "==" { equal } else { not(&equal) }).into(), None));
        }
        if matches!(op, "in" | "not in") {
            let found = match &b {
                Val::List { len, most: Some(most), item, .. } => {
                    let mut found = Expr::lit(0);
                    for i in (0..*most as i64).map(Expr::lit) {
                        found = Expr::ite(and(&less(&i, len), &equals(&a, &item.at(&i))?), one(), found);
                    }
                    found
                }
                Val::Table(items) => {
                    let mut found = Expr::lit(0);
                    for (key, _) in items {
                        found = Expr::ite(equals(&a, key)?, one(), found);
                    }
                    found
                }
                other => return Err(format!("in needs a list, not {}", other.what())),
            };
            return Ok((Num::yes_no(if op == "in" { found } else { not(&found) }).into(), None));
        }
        match (op, &a, &b) {
            // [x] * n and lists put together, as Python people split money.
            ("*", Val::List { len, item, most, .. }, Val::Num(n)) | ("*", Val::Num(n), Val::List { len, item, most, .. }) => {
                let times = n.floor();
                let times = Expr::ite(less(&times, &Expr::lit(0)), Expr::lit(0), times);
                let item = match most {
                    Some(1) => item.at(&Expr::lit(0)),
                    _ => item.at(&Expr::binary(Op::Mod, Expr::idx(), len.clone())),
                };
                let most = times.as_lit().and_then(|t| most.map(|m| m * t as usize)).filter(|m| *m <= 64);
                return Ok((Val::List { len: mul(len, &times), most, filled: false, item: Box::new(item) }, None));
            }
            ("+", Val::List { len: la, item: ia, most: ma, .. }, Val::List { len: lb, item: ib, most: mb, .. }) => {
                let first = less(&Expr::idx(), la);
                let item = merge_value(&first, (**ia).clone(), ib.at(&sub(&Expr::idx(), la)))?;
                let most = ma.and_then(|a| mb.map(|b| a + b)).filter(|m| *m <= 64);
                return Ok((Val::List { len: add(la, lb), most, filled: false, item: Box::new(item) }, None));
            }
            ("+", Val::Text(_), _) | ("+", _, Val::Text(_)) => {
                return Err(String::from("texts cannot be put together: return the parts under their own names"));
            }
            _ => {}
        }
        let (a, b) = (num(&a)?, num(&b)?);
        let value = match op {
            "+" => a.plus(&b),
            "-" => a.plus(&b.minus()),
            "*" => a.times(&b),
            "/" | "//" | "%" => {
                let (inverse, ok) = b.inverse();
                let mut q = a.times(&inverse);
                if op != "/" {
                    q = Num::whole(q.floor());
                }
                if op == "%" {
                    q = match (a.d.as_lit(), b.d.as_lit(), b.n.as_lit()) {
                        (Some(1), Some(1), Some(1..)) => Num::whole(Expr::binary(Op::Mod, a.n, b.n)),
                        _ => a.plus(&b.times(&q).minus()),
                    };
                }
                return Ok((q.into(), ok));
            }
            "**" => {
                let power = b.n.as_lit().filter(|_| b.d.as_lit() == Some(1)).ok_or(
                    "not possible here: ** with anything but a whole number written out, such as x ** 2",
                )?;
                if !(-6..=6).contains(&power) {
                    return Err(String::from("** only up to 6"));
                }
                let base = a;
                let up = (0..power.unsigned_abs()).fold(Num::whole(one()), |p, _| p.times(&base));
                if power < 0 {
                    let (inverse, ok) = up.inverse();
                    return Ok((inverse.into(), ok));
                }
                up
            }
            "<" => Num::yes_no(a.less(&b)),
            ">" => Num::yes_no(b.less(&a)),
            "<=" => Num::yes_no(not(&b.less(&a))),
            ">=" => Num::yes_no(not(&a.less(&b))),
            _ => return Err(format!("{op} is not understood")),
        };
        Ok((value.into(), None))
    }

    fn call(&mut self, f: &str, args: Vec<Val>) -> Result<(Val, Option<Expr>), String> {
        // sum(a, b) is not Python, but what is meant is clear; min and max
        // take both.
        let items = |args: &[Val]| -> Result<(Expr, usize, Val, bool), String> {
            let list = match args {
                [list @ Val::List { .. }] => list.clone(),
                many => list_of(many.to_vec())?,
            };
            match list {
                Val::List { len, most: Some(most), item, filled } => Ok((len, most, *item, filled)),
                _ => Err(format!("{f} needs a list whose length is known")),
            }
        };
        let value: Val = match (f, args.as_slice()) {
            ("round", [x]) => Num::whole(num(x)?.rounded(0)).into(),
            ("round", [x, k]) => {
                let k = num(k)?.n.as_lit().filter(|k| (0..=MAX_DECIMALS as i64).contains(k)).ok_or("round(x, digits) takes 0 to 6 digits, written out")?;
                let x = num(x)?;
                if x.decimals().is_some_and(|d| d as i64 <= k) { x.into() } else { Num::fraction(x.rounded(k as u32), Expr::lit(ten(k as u32))).into() }
            }
            ("floor", [x]) => Num::whole(num(x)?.floor()).into(),
            ("ceil", [x]) => Num::whole(mul(&num(x)?.minus().floor(), &Expr::lit(-1))).into(),
            ("int" | "trunc", [x]) => {
                let x = num(x)?;
                match x.d.as_lit() {
                    Some(1) => Num::whole(x.n).into(),
                    _ => {
                        let up = mul(&x.minus().floor(), &Expr::lit(-1));
                        Num::whole(Expr::ite(less(&x.n, &Expr::lit(0)), up, x.floor())).into()
                    }
                }
            }
            ("float", [x]) => Num { yes_no: false, ..num(x)? }.into(),
            ("bool", [x]) => Num::yes_no(truth(x)?).into(),
            ("str", [x @ Val::Text(_)]) => x.clone(),
            ("str" | "format", _) => return Err(String::from("numbers stay numbers: return them under their own names")),
            ("abs" | "fabs", [x]) => {
                let x = num(x)?;
                Num { n: Expr::ite(less(&x.n, &Expr::lit(0)), x.minus().n, x.n.clone()), d: x.d, yes_no: false }.into()
            }
            ("len", [Val::List { len, .. }]) => Num::whole(len.clone()).into(),
            ("list" | "tuple", [x @ Val::List { .. }]) => x.clone(),
            ("range", [n]) => range(Expr::lit(0), num(n)?.floor()),
            ("range", [a, b]) => range(num(a)?.floor(), num(b)?.floor()),
            ("sum", _) => {
                let (len, most, item, _) = items(&args)?;
                let mut all = Num::whole(Expr::lit(0));
                for i in (0..most as i64).map(Expr::lit) {
                    let x = num(&item.at(&i))?;
                    all = all.plus(&Num { n: Expr::ite(less(&i, &len), x.n, Expr::lit(0)), d: x.d, yes_no: false });
                }
                all.into()
            }
            ("min" | "max", [_, ..]) => {
                let (len, most, item, filled) = items(&args)?;
                let xs = (0..most.max(1) as i64).map(|i| num(&item.at(&Expr::lit(i)))).collect::<Result<Vec<_>, _>>()?;
                let better = |a: &Num, b: &Num| if f == "min" { a.less(b) } else { b.less(a) };
                // In pairs, then pairs of those: one after the other would
                // write the best so far out twice at each step.
                let mut round: Vec<(Num, Expr)> = xs
                    .into_iter()
                    .enumerate()
                    .map(|(i, x)| (x, if filled { one() } else { less(&Expr::lit(i as i64), &len) }))
                    .collect();
                while round.len() > 1 {
                    round = round
                        .chunks(2)
                        .map(|pair| match pair {
                            // If the second is there, so is the first.
                            [(a, there), (b, too)] => (merge_num(&and(too, &better(b, a)), b, a), there.clone()),
                            rest => rest[0].clone(),
                        })
                        .collect();
                }
                let best = round.remove(0).0;
                let some = less(&Expr::lit(0), &len);
                return Ok((best.into(), if some.as_lit() == Some(1) { None } else { Some(some) }));
            }
            ("random" | "randint", [a, b]) => {
                let (a, b) = (num(a)?.floor(), num(b)?.floor());
                let n = add(&sub(&b, &a), &one());
                let roll = self.give(Kind::Random)?;
                let some = less(&Expr::lit(0), &n);
                let value = Num::whole(add(&a, &Expr::binary(Op::Mod, roll, n))).into();
                return Ok((value, if some.as_lit() == Some(1) { None } else { Some(some) }));
            }
            ("choice", [Val::List { len, item, .. }]) => {
                let roll = self.give(Kind::Random)?;
                item.at(&Expr::binary(Op::Mod, roll, len.clone()))
            }
            ("today", []) => Num::whole(self.give(Kind::Today)?).into(),
            ("days", [y, m, d]) => {
                let whole = |v: &Val| num(v).map(|n| n.floor());
                Num::whole(days(&whole(y)?, &whole(m)?, &whole(d)?)).into()
            }
            // A date argument is one already.
            ("days", [n]) => num(n)?.clone().into(),
            ("days", _) => return Err(String::from("days(year, month, day) takes three numbers. A date argument already is the number of its day: subtract one from the other")),
            ("sqrt" | "pow" | "exp" | "log" | "sin" | "cos" | "tan", _) => {
                return Err(format!("not possible here: {f}"));
            }
            _ => return Err(format!("{f}() is not available with these arguments")),
        };
        Ok((value, None))
    }
}

/// Days from 1 January 1970 to a date of the Gregorian calendar (Howard
/// Hinnant's days_from_civil; Lean's division already rounds down).
fn days(y: &Expr, m: &Expr, d: &Expr) -> Expr {
    let lit = Expr::lit;
    let early = less(m, &lit(3));
    let y = Expr::ite(early.clone(), sub(y, &one()), y.clone());
    let m = Expr::ite(early, add(m, &lit(9)), sub(m, &lit(3)));
    let in_year = add(&div(&add(&mul(&m, &lit(153)), &lit(2)), &lit(5)), d);
    let leap = add(&sub(&div(&y, &lit(4)), &div(&y, &lit(100))), &div(&y, &lit(400)));
    add(&add(&mul(&y, &lit(365)), &leap), &sub(&in_year, &lit(719_469)))
}

fn range(from: Expr, to: Expr) -> Val {
    let len = sub(&to, &from);
    let most = len.as_lit().map(|n| n.max(0) as usize).filter(|n| *n <= 64);
    let len = Expr::ite(less(&len, &Expr::lit(0)), Expr::lit(0), len);
    Val::List { len, most, filled: false, item: Box::new(Num::whole(add(&from, &Expr::idx())).into()) }
}

fn num(v: &Val) -> Result<Num, String> {
    match v {
        Val::Num(n) => Ok(n.clone()),
        other => Err(format!("{} is used as a number", other.what())),
    }
}

/// 1 if the value counts as true.
fn truth(v: &Val) -> Result<Expr, String> {
    match v {
        Val::Num(n) if n.yes_no => Ok(n.n.clone()),
        Val::Num(n) => Ok(not(&same(&n.n, &Expr::lit(0)))),
        Val::List { len, .. } => Ok(less(&Expr::lit(0), len)),
        other => Err(format!("{} is neither true nor false", other.what())),
    }
}

fn equals(a: &Val, b: &Val) -> Result<Expr, String> {
    match (a, b) {
        (Val::Num(a), Val::Num(b)) => {
            let (a, b, _) = a.shared(b);
            Ok(same(&a, &b))
        }
        (Val::Text(a), Val::Text(b)) => Ok(same(a, b)),
        (Val::Nothing, Val::Nothing) => Ok(one()),
        // Python too says that 1 is not "1".
        _ => Ok(Expr::lit(0)),
    }
}

fn list_of(values: Vec<Val>) -> Result<Val, String> {
    let n = values.len();
    if n > 64 {
        return Err(String::from("the list is too long"));
    }
    if let Some(item) = progression(&values) {
        return Ok(Val::List { len: Expr::lit(n as i64), most: Some(n), filled: true, item: Box::new(item) });
    }
    let mut item: Option<Val> = None;
    for (i, v) in values.into_iter().enumerate().rev() {
        if matches!(v, Val::List { .. } | Val::Table(_) | Val::Nothing) {
            return Err(format!("{} inside a list", v.what()));
        }
        item = Some(match item {
            None => v,
            Some(rest) => merge_value(&same(&Expr::idx(), &Expr::lit(i as i64)), v, rest)?,
        });
    }
    let item = item.unwrap_or(Num::whole(Expr::lit(0)).into());
    Ok(Val::List { len: Expr::lit(n as i64), most: Some(n), filled: true, item: Box::new(item) })
}

/// Texts that follow each other in the table, or numbers at the same
/// distance: then an item needs no search, only its position.
fn progression(values: &[Val]) -> Option<Val> {
    let part = |v: &Val| match v {
        Val::Text(t) => t.as_lit(),
        Val::Num(n) if n.d.as_lit() == Some(1) && !n.yes_no => n.n.as_lit(),
        _ => None,
    };
    let text = matches!(values.first()?, Val::Text(_));
    if values.iter().any(|v| matches!(v, Val::Text(_)) != text) {
        return None;
    }
    let (first, second) = (part(values.first()?)?, part(values.get(1)?)?);
    let step = second.checked_sub(first)?;
    for (i, v) in values.iter().enumerate() {
        if part(v)? != first.checked_add(step.checked_mul(i as i64)?)? {
            return None;
        }
    }
    let item = add(&mul(&Expr::idx(), &Expr::lit(step)), &Expr::lit(first));
    Some(if text { Val::Text(item) } else { Num::whole(item).into() })
}

/// The entry for `key`, and whether there is one.
fn lookup(items: &[(Val, Val)], key: &Val, other: Option<Val>) -> Result<(Val, Option<Expr>), String> {
    let mut found = other.as_ref().map(|_| one());
    let mut value = other.filter(|o| !matches!(o, Val::Nothing));
    if value.is_none() {
        found = Some(Expr::lit(0));
    }
    for (k, v) in items.iter().rev() {
        let here = equals(key, k)?;
        found = found.map(|f| Expr::ite(here.clone(), one(), f));
        value = Some(match value {
            None => v.clone(),
            Some(rest) => merge_value(&here, v.clone(), rest)?,
        });
    }
    let found = found.filter(|f| f.as_lit() != Some(1));
    Ok((value.ok_or("the table is empty")?, found))
}

fn merge_ok(c: &Expr, a: &Option<Expr>, b: &Option<Expr>) -> Option<Expr> {
    if a.is_none() && b.is_none() {
        return None;
    }
    let or_one = |x: &Option<Expr>| x.clone().unwrap_or(one());
    let ok = Expr::ite(c.clone(), or_one(a), or_one(b));
    if ok.as_lit() == Some(1) { None } else { Some(ok) }
}

fn merge_num(c: &Expr, a: &Num, b: &Num) -> Num {
    let yes_no = a.yes_no && b.yes_no;
    if a.d == b.d || (a.d.as_lit().is_some() && b.d.as_lit().is_some()) {
        let (a, b, d) = a.shared(b);
        return Num { n: Expr::ite(c.clone(), a, b), d, yes_no };
    }
    Num { n: Expr::ite(c.clone(), a.n.clone(), b.n.clone()), d: Expr::ite(c.clone(), a.d.clone(), b.d.clone()), yes_no }
}

/// `a` if `c`, else `b`.
fn merge_value(c: &Expr, a: Val, b: Val) -> Result<Val, String> {
    match c.as_lit() {
        Some(0) => return Ok(b),
        Some(_) => return Ok(a),
        None => {}
    }
    Ok(match (a, b) {
        (Val::Num(a), Val::Num(b)) => merge_num(c, &a, &b).into(),
        (Val::Text(a), Val::Text(b)) => Val::Text(Expr::ite(c.clone(), a, b)),
        (Val::List { len: la, most: ma, item: ia, .. }, Val::List { len: lb, most: mb, item: ib, .. }) => Val::List {
            filled: false,
            len: Expr::ite(c.clone(), la, lb),
            most: ma.and_then(|a| mb.map(|b| a.max(b))),
            item: Box::new(merge_value(c, *ia, *ib)?),
        },
        (Val::Nothing, Val::Nothing) => Val::Nothing,
        (a, b) => return Err(format!("a value is {} one way and {} the other: keep to one", a.what(), b.what())),
    })
}

/// The results of two ways through the function. A name only one of them
/// returns is there only on that way.
fn merge(c: &Expr, (yes, yes_ok): Returned, (no, no_ok): Returned) -> Result<Returned, String> {
    let there = |t: &Option<Expr>| t.clone().unwrap_or(one());
    let mut out = Vec::new();
    let mut no: Vec<_> = no.into_iter().map(Some).collect();
    for (name, a, ta) in yes {
        let other = no.iter_mut().find(|o| o.as_ref().is_some_and(|(n, _, _)| *n == name)).and_then(Option::take);
        let (value, t) = match other {
            Some((_, b, tb)) => {
                let t = Expr::ite(c.clone(), there(&ta), there(&tb));
                let value = match (a, b) {
                    (Val::Nothing, b) => b,
                    (a, Val::Nothing) => a,
                    (a, b) => merge_value(c, a, b).map_err(|e| format!("{name}: {e}"))?,
                };
                (value, t)
            }
            None => (a, Expr::ite(c.clone(), there(&ta), Expr::lit(0))),
        };
        out.push((name, value, Some(t).filter(|t| t.as_lit() != Some(1))));
    }
    for (name, b, tb) in no.into_iter().flatten() {
        out.push((name, b, Some(Expr::ite(c.clone(), Expr::lit(0), there(&tb)))));
    }
    Ok((out, merge_ok(c, &yes_ok, &no_ok)))
}
