//! gen's Cell language on the device: what a program means, and the
//! compiler to machine code.
//!
//! The language is the one of proof-carrying Cells (proofs/Gen/Cell.lean):
//! small, total, integers in and integers out, no system call but the one
//! that hands over the result. `tools/pcc.py` compiles it on a computer;
//! this is the same compiler for a device that has none at hand. Both write
//! the same bytes for the same program (`tools/formula_check.py`), so a
//! Cell made here can be checked there by Lean, and the other way round.
//!
//! Pure: `verify/` tests it on the host.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// As in `tools/pcc.py`.
const MAX_DEPTH: u32 = 64;
const MAX_FIELDS: usize = 32;
/// Nodes of one program at most: a few hundred bytes of source cannot grow
/// into a Cell that fills its window.
pub const MAX_NODES: u32 = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    /// Lean's `Int` division: the remainder is never negative; `x / 0 = 0`.
    Div,
    Mod,
    Lt,
    Eq,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Node {
    Lit(i64),
    Arg(usize),
    Idx,
    Binary(Op, Expr, Expr),
    Ite(Expr, Expr, Expr),
}

/// An integer expression. Parts may be shared, so what is counted is the
/// size written out.
#[derive(Clone, Debug)]
pub struct Expr {
    node: Rc<Node>,
    size: u32,
    depth: u32,
}

impl PartialEq for Expr {
    fn eq(&self, other: &Expr) -> bool {
        Rc::ptr_eq(&self.node, &other.node) || (self.size == other.size && self.depth == other.depth && self.node == other.node)
    }
}
impl Eq for Expr {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Field {
    Int(Expr),
    /// Its length, and the element at `Idx`.
    List(Expr, Expr),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub params: Vec<String>,
    pub fields: Vec<(String, Field)>,
}

/// The constructors simplify what is known now.
impl Expr {
    fn new(node: Node) -> Expr {
        let (size, depth) = match &node {
            Node::Binary(_, a, b) => (a.size.saturating_add(b.size), a.depth.max(b.depth)),
            Node::Ite(c, a, b) => (c.size.saturating_add(a.size).saturating_add(b.size), c.depth.max(a.depth).max(b.depth)),
            _ => (0, 0),
        };
        Expr { node: Rc::new(node), size: size.saturating_add(1), depth: depth.saturating_add(1) }
    }

    pub fn node(&self) -> &Node {
        &self.node
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn lit(n: i64) -> Expr {
        Expr::new(Node::Lit(n))
    }

    pub fn arg(k: usize) -> Expr {
        Expr::new(Node::Arg(k))
    }

    pub fn idx() -> Expr {
        Expr::new(Node::Idx)
    }

    pub fn as_lit(&self) -> Option<i64> {
        match *self.node {
            Node::Lit(n) => Some(n),
            _ => None,
        }
    }

    pub fn binary(op: Op, a: Expr, b: Expr) -> Expr {
        if let (Some(x), Some(y)) = (a.as_lit(), b.as_lit())
            && let Some(n) = apply(op, x, y)
        {
            return Expr::lit(n);
        }
        match (op, a.as_lit(), b.as_lit()) {
            (Op::Add, Some(0), _) | (Op::Mul, Some(1), _) => return b,
            (Op::Add | Op::Sub, _, Some(0)) | (Op::Mul | Op::Div, _, Some(1)) => return a,
            // Gather constant factors: (x * 3) * 5 is x * 15.
            (Op::Mul, Some(_), None) => return Expr::binary(op, b, a),
            (Op::Mul, None, Some(y)) => {
                if let Node::Binary(Op::Mul, x, z) = a.node()
                    && let Some(n) = z.as_lit().and_then(|z| z.checked_mul(y))
                {
                    return Expr::binary(op, x.clone(), Expr::lit(n));
                }
            }
            _ => {}
        }
        Expr::new(Node::Binary(op, a, b))
    }

    pub fn ite(c: Expr, a: Expr, b: Expr) -> Expr {
        match c.as_lit() {
            Some(0) => b,
            Some(_) => a,
            None if a == b => a,
            None => Expr::new(Node::Ite(c, a, b)),
        }
    }

    /// As written, nothing simplified (for tests of the compiler).
    #[allow(dead_code)]
    pub fn raw(op: Op, a: Expr, b: Expr) -> Expr {
        Expr::new(Node::Binary(op, a, b))
    }

    #[allow(dead_code)]
    pub fn raw_ite(c: Expr, a: Expr, b: Expr) -> Expr {
        Expr::new(Node::Ite(c, a, b))
    }

    /// The same with `index` for the element's position.
    pub fn at(&self, index: &Expr) -> Expr {
        if !self.has_idx() {
            return self.clone();
        }
        match self.node() {
            Node::Idx => index.clone(),
            Node::Binary(op, a, b) => Expr::binary(*op, a.at(index), b.at(index)),
            Node::Ite(c, a, b) => Expr::ite(c.at(index), a.at(index), b.at(index)),
            _ => self.clone(),
        }
    }

    pub fn has_idx(&self) -> bool {
        match self.node() {
            Node::Idx => true,
            Node::Binary(_, a, b) => a.has_idx() || b.has_idx(),
            Node::Ite(c, a, b) => c.has_idx() || a.has_idx() || b.has_idx(),
            _ => false,
        }
    }

    fn uses(&self, arg: usize) -> bool {
        match self.node() {
            Node::Arg(k) => *k == arg,
            Node::Binary(_, a, b) => a.uses(arg) || b.uses(arg),
            Node::Ite(c, a, b) => c.uses(arg) || a.uses(arg) || b.uses(arg),
            _ => false,
        }
    }

    /// `None` where the Cell stops because 64 bits are not enough.
    fn eval(&self, args: &[i64], idx: i64) -> Option<i64> {
        Some(match self.node() {
            Node::Lit(n) => *n,
            Node::Arg(k) => args.get(*k).copied().unwrap_or(0),
            Node::Idx => idx,
            Node::Binary(op, a, b) => {
                let a = a.eval(args, idx)?;
                apply(*op, a, b.eval(args, idx)?)?
            }
            Node::Ite(c, a, b) => if c.eval(args, idx)? != 0 { a.eval(args, idx)? } else { b.eval(args, idx)? },
        })
    }

    fn lean(&self, out: &mut String) {
        match self.node() {
            Node::Lit(n) => out.push_str(&format!("(.lit ({n}))")),
            Node::Arg(k) => out.push_str(&format!("(.arg {k})")),
            Node::Idx => out.push_str(".idx"),
            Node::Binary(op, a, b) => {
                out.push_str(match op {
                    Op::Add => "(.add ",
                    Op::Sub => "(.sub ",
                    Op::Mul => "(.mul ",
                    Op::Div => "(.div ",
                    Op::Mod => "(.mod ",
                    Op::Lt => "(.lt ",
                    Op::Eq => "(.eq ",
                });
                a.lean(out);
                out.push(' ');
                b.lean(out);
                out.push(')');
            }
            Node::Ite(c, a, b) => {
                out.push_str("(.ite ");
                for (e, after) in [(c, ' '), (a, ' '), (b, ')')] {
                    e.lean(out);
                    out.push(after);
                }
            }
        }
    }

    /// As ordinary Lean arithmetic over `names`.
    fn math(&self, names: &[String], out: &mut String) {
        let mut infix = |open: &str, a: &Expr, op: &str, b: &Expr, close: &str| {
            out.push_str(open);
            a.math(names, out);
            out.push_str(op);
            b.math(names, out);
            out.push_str(close);
        };
        match self.node() {
            Node::Lit(n) => out.push_str(&format!("({n} : Int)")),
            Node::Arg(k) => out.push_str(names.get(*k).map_or("(0 : Int)", |n| n)),
            Node::Idx => out.push_str("(Int.ofNat i)"),
            Node::Binary(Op::Add, a, b) => infix("(", a, " + ", b, ")"),
            Node::Binary(Op::Sub, a, b) => infix("(", a, " - ", b, ")"),
            Node::Binary(Op::Mul, a, b) => infix("(", a, " * ", b, ")"),
            Node::Binary(Op::Div, a, b) => infix("(", a, " / ", b, ")"),
            Node::Binary(Op::Mod, a, b) => infix("(", a, " % ", b, ")"),
            Node::Binary(Op::Lt, a, b) => infix("(if ", a, " < ", b, " then (1 : Int) else (0 : Int))"),
            Node::Binary(Op::Eq, a, b) => infix("(if ", a, " = ", b, " then (1 : Int) else (0 : Int))"),
            Node::Ite(c, a, b) => {
                out.push_str("(if ");
                c.math(names, out);
                out.push_str(" ≠ 0 then ");
                a.math(names, out);
                out.push_str(" else ");
                b.math(names, out);
                out.push(')');
            }
        }
    }
}

fn apply(op: Op, a: i64, b: i64) -> Option<i64> {
    match op {
        Op::Add => a.checked_add(b),
        Op::Sub => a.checked_sub(b),
        Op::Mul => a.checked_mul(b),
        Op::Div if b == 0 => Some(0),
        Op::Div => a.checked_div_euclid(b),
        Op::Mod if b == 0 => Some(a),
        // i64::MIN % -1 is 0, though the quotient does not fit.
        Op::Mod => Some(a.wrapping_rem_euclid(b)),
        Op::Lt => Some((a < b) as i64),
        Op::Eq => Some((a == b) as i64),
    }
}

impl Program {
    /// What the program returns for `args`, as the JSON text its Cell
    /// writes; `None` where the Cell stops with an overflow.
    pub fn run(&self, args: &[i64]) -> Option<String> {
        let mut out = String::from("{");
        for (i, (name, field)) in self.fields.iter().enumerate() {
            out.push_str(&format!("{}\"{name}\":", if i == 0 { "" } else { "," }));
            match field {
                Field::Int(e) => out.push_str(&e.eval(args, 0)?.to_string()),
                Field::List(len, e) => {
                    let items: Option<Vec<String>> =
                        (0..len.eval(args, 0)?.max(0)).map(|i| e.eval(args, i).map(|n| n.to_string())).collect();
                    out.push_str(&format!("[{}]", items?.join(",")));
                }
            }
        }
        out.push('}');
        Some(out)
    }

    /// Does the result depend on argument `arg` at all?
    pub fn uses(&self, arg: usize) -> bool {
        self.fields.iter().any(|(_, f)| match f {
            Field::Int(e) => e.uses(arg),
            Field::List(len, e) => len.uses(arg) || e.uses(arg),
        })
    }

    /// The program as a Lean term of type `Gen.Program`.
    pub fn lean(&self) -> String {
        let mut out = format!("{{ params := {:?}, fields := [", self.params);
        for (i, (name, field)) in self.fields.iter().enumerate() {
            out.push_str(&format!("{}({name:?}, ", if i == 0 { "" } else { ", " }));
            match field {
                Field::Int(e) => {
                    out.push_str(".int ");
                    e.lean(&mut out);
                }
                Field::List(len, e) => {
                    out.push_str(".list ");
                    len.lean(&mut out);
                    out.push(' ');
                    e.lean(&mut out);
                }
            }
            out.push(')');
        }
        out.push_str("] }");
        out
    }

    /// What it returns, as a Lean proposition about `out` in ordinary
    /// arithmetic: the `post` of a spec (docs/verification.md).
    pub fn lean_post(&self) -> String {
        let mut out = String::from("out = [");
        for (i, (name, field)) in self.fields.iter().enumerate() {
            out.push_str(&format!("{}({name:?}, ", if i == 0 { "" } else { ", " }));
            match field {
                Field::Int(e) => {
                    out.push_str(".int ");
                    e.math(&self.params, &mut out);
                }
                Field::List(len, e) => {
                    out.push_str(".list ((List.range (");
                    len.math(&self.params, &mut out);
                    out.push_str(").toNat).map fun (i : Nat) => ");
                    e.math(&self.params, &mut out);
                    out.push(')');
                }
            }
            out.push(')');
        }
        out.push(']');
        out
    }

    /// Position-independent AArch64 code for `cell::run_proved`, byte for
    /// byte what `tools/pcc.py` and an assembler make of the program.
    pub fn compile(&self) -> Result<Vec<u8>, String> {
        let exprs = || self.fields.iter().flat_map(|(_, f)| match f {
            Field::Int(e) => alloc::vec![e],
            Field::List(len, e) => alloc::vec![len, e],
        });
        if exprs().fold(0u32, |n, e| n.saturating_add(e.size)) > MAX_NODES || exprs().any(|e| e.depth > MAX_DEPTH) {
            return Err(String::from("the calculation is too long"));
        }
        if self.fields.is_empty() || self.fields.len() > MAX_FIELDS || self.params.len() > 4095 {
            return Err(String::from("too many values, or none"));
        }
        let plain = |s: &str| s.bytes().all(|b| (0x20..0x7f).contains(&b) && b != b'"' && b != b'\\');
        if !self.fields.iter().all(|(name, _)| plain(name)) {
            return Err(String::from("the names of results must be plain ASCII"));
        }
        let mut c = Compiler::default();
        c.move_reg(19, 0); // arguments
        c.move_reg(20, 2); // result buffer
        c.move_reg(21, 3); // its size
        c.movz(22, 0); // bytes written
        c.emit(0xf100_001f | (self.params.len() as u32) << 10 | 1 << 5); // cmp x1, #params
        c.jump(Jump::Cond(NE), To::Runtime(OVERFLOW));
        c.program(&self.fields, self.params.len());
        c.jump(Jump::Always, To::Runtime(FINISH));
        Ok(c.finish())
    }
}

/// The part every Cell shares (`RUNTIME` in tools/pcc.py), assembled, and
/// where its labels are. `tools/formula_check.py --runtime` writes it.
static RUNTIME: &[u8] = include_bytes!("cell_runtime.bin");
const FINISH: usize = 0;
const OVERFLOW: usize = 0x0c;
const PUT_STR: usize = 0x34;
const PUT_INT: usize = 0x60;
const EDIV: usize = 0xbc;
const EMOD: usize = 0x10c;

const EQ: u32 = 0;
const NE: u32 = 1;
const VS: u32 = 6;
const GE: u32 = 10;

#[derive(Clone, Copy)]
enum Jump {
    Always,
    Call,
    Cond(u32),
    /// If the register is zero.
    Zero(u32),
}

#[derive(Clone, Copy)]
enum To {
    Label(usize),
    Runtime(usize),
}

#[derive(Default)]
struct Compiler {
    code: Vec<u32>,
    /// Where each label is, once placed.
    labels: Vec<usize>,
    jumps: Vec<(usize, Jump, To)>,
    /// The instructions that take the address of a string.
    strings: Vec<(usize, String)>,
}

impl Compiler {
    fn emit(&mut self, word: u32) {
        self.code.push(word);
    }

    fn move_reg(&mut self, to: u32, from: u32) {
        self.emit(0xaa00_03e0 | from << 16 | to);
    }

    fn movz(&mut self, to: u32, n: u32) {
        self.emit(0xd280_0000 | n << 5 | to);
    }

    fn label(&mut self) -> usize {
        self.labels.push(usize::MAX);
        self.labels.len() - 1
    }

    fn place(&mut self, label: usize) {
        self.labels[label] = self.code.len();
    }

    fn jump(&mut self, kind: Jump, to: To) {
        self.jumps.push((self.code.len(), kind, to));
        self.emit(0);
    }

    fn put(&mut self, text: &str) {
        self.strings.push((self.code.len(), String::from(text)));
        self.emit(0);
        self.movz(1, text.len() as u32);
        self.jump(Jump::Call, To::Runtime(PUT_STR));
    }

    /// Evaluate into x0, with x1 to x3 and the stack.
    fn expr(&mut self, e: &Expr, params: usize) {
        match e.node() {
            Node::Lit(n) => {
                let bits = *n as u64;
                self.movz(0, (bits & 0xffff) as u32);
                for half in 1..4 {
                    let part = (bits >> (16 * half) & 0xffff) as u32;
                    if part != 0 {
                        self.emit(0xf280_0000 | half << 21 | part << 5);
                    }
                }
            }
            Node::Arg(k) if *k < params => self.emit(0xf940_0000 | (*k as u32) << 10 | 19 << 5),
            Node::Arg(_) => self.movz(0, 0),
            Node::Idx => self.move_reg(0, 23),
            Node::Binary(op, a, b) => {
                self.expr(a, params);
                self.emit(0xf81f_0fe0); // str x0, [sp, #-16]!
                self.expr(b, params);
                self.move_reg(1, 0);
                self.emit(0xf841_07e0); // ldr x0, [sp], #16
                self.binary(*op);
            }
            Node::Ite(c, a, b) => {
                let (other, done) = (self.label(), self.label());
                self.expr(c, params);
                self.jump(Jump::Zero(0), To::Label(other));
                self.expr(a, params);
                self.jump(Jump::Always, To::Label(done));
                self.place(other);
                self.expr(b, params);
                self.place(done);
            }
        }
    }

    fn binary(&mut self, op: Op) {
        match op {
            Op::Add | Op::Sub => {
                self.emit(if op == Op::Add { 0xab01_0000 } else { 0xeb01_0000 }); // adds/subs x0, x0, x1
                self.jump(Jump::Cond(VS), To::Runtime(OVERFLOW));
            }
            Op::Mul => {
                self.emit(0x9b01_7c02); // mul x2, x0, x1
                self.emit(0x9b41_7c03); // smulh x3, x0, x1
                self.emit(0xeb82_fc7f); // cmp x3, x2, asr #63
                self.jump(Jump::Cond(NE), To::Runtime(OVERFLOW));
                self.move_reg(0, 2);
            }
            Op::Div => self.jump(Jump::Call, To::Runtime(EDIV)),
            Op::Mod => self.jump(Jump::Call, To::Runtime(EMOD)),
            Op::Lt | Op::Eq => {
                self.emit(0xeb01_001f); // cmp x0, x1
                // cset x0: "increment unless" the opposite condition.
                self.emit(0x9a9f_07e0 | (if op == Op::Lt { GE } else { EQ ^ 1 }) << 12);
            }
        }
    }

    fn program(&mut self, fields: &[(String, Field)], params: usize) {
        self.movz(23, 0);
        self.put("{");
        for (i, (name, field)) in fields.iter().enumerate() {
            self.put(&format!("{}\"{name}\":", if i == 0 { "" } else { "," }));
            self.movz(23, 0);
            match field {
                Field::Int(e) => {
                    self.expr(e, params);
                    self.jump(Jump::Call, To::Runtime(PUT_INT));
                }
                Field::List(len, e) => {
                    let (next, first, done) = (self.label(), self.label(), self.label());
                    self.expr(len, params);
                    self.move_reg(24, 0);
                    self.put("[");
                    self.movz(23, 0);
                    self.place(next);
                    self.emit(0xeb18_02ff); // cmp x23, x24
                    self.jump(Jump::Cond(GE), To::Label(done));
                    self.jump(Jump::Zero(23), To::Label(first));
                    self.put(",");
                    self.place(first);
                    self.emit(0xf81f_0ff8); // str x24, [sp, #-16]!
                    self.expr(e, params);
                    self.jump(Jump::Call, To::Runtime(PUT_INT));
                    self.emit(0xf841_07f8); // ldr x24, [sp], #16
                    self.emit(0x9100_06f7); // add x23, x23, #1
                    self.jump(Jump::Always, To::Label(next));
                    self.place(done);
                    self.put("]");
                }
            }
        }
        self.put("}");
    }

    fn finish(mut self) -> Vec<u8> {
        let runtime = self.code.len() * 4;
        for (at, kind, to) in core::mem::take(&mut self.jumps) {
            let target = match to {
                To::Label(l) => self.labels[l] as i64,
                To::Runtime(offset) => ((runtime + offset) / 4) as i64,
            };
            // MAX_NODES keeps every distance far below the 1 MB that the
            // shortest of these can reach.
            let by = (target - at as i64) as u32;
            self.code[at] = match kind {
                Jump::Always => 0x1400_0000 | by & 0x3ff_ffff,
                Jump::Call => 0x9400_0000 | by & 0x3ff_ffff,
                Jump::Cond(c) => 0x5400_0000 | (by & 0x7_ffff) << 5 | c,
                Jump::Zero(r) => 0xb400_0000 | (by & 0x7_ffff) << 5 | r,
            };
        }
        let mut end = runtime + RUNTIME.len();
        for (at, text) in &self.strings {
            let by = (end - at * 4) as u32;
            self.code[*at] = 0x1000_0000 | (by & 3) << 29 | (by >> 2 & 0x7_ffff) << 5; // adr x0
            end += text.len();
        }
        let mut out: Vec<u8> = self.code.iter().flat_map(|w| w.to_le_bytes()).collect();
        out.extend_from_slice(RUNTIME);
        for (_, text) in &self.strings {
            out.extend_from_slice(text.as_bytes());
        }
        out
    }
}
