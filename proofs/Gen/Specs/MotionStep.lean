import Gen.Cell
-- function: motion#step
-- description: The next command for one joint of a body gen is moving. Internal to gen: only motion#move calls it (docs/motion.md). Args: {"now": the angle gen last commanded, "want": the angle asked for, "low", "high": the joint's range, "pace": the most it may turn in one step, "felt": the angle the joint is at, "give": how far it may be from the command, "force": the joint's strongest force, "holding": 0|1}. Result: {"now", "force", "holding": integers; now and holding are handed back with the next step}.

/-!
# Spec: `motion#step` (trusted)

What gen may ask of one joint of a human body, one step at a time
(docs/motion.md). Angles are in tenths of a degree, forces in tenths of a
newton metre; the spec does not depend on either.

- The command moves toward the angle asked for, brought into the joint's
  range first, by at most `pace`.
- The force allowed is the joint's own limit, never more.
- If the joint is further than `give` from where gen last asked it to be,
  something or someone holds it: gen lets go (`force` 0), and does not take
  hold again by itself.

`Gen/Motion.lean` proves what follows for a whole movement.
-/

namespace Gen.Specs.MotionStep

/-- `x`, or the end of the range it is past. -/
def within (low high x : Int) : Int :=
  if x < low then low else if high < x then high else x

/-- From `now` toward `goal`, by at most `pace`. -/
def toward (now goal pace : Int) : Int :=
  if now + pace < goal then now + pace
  else if goal < now - pace then now - pace
  else goal

/-- Is the joint about where gen asked it to be? -/
def near (now felt give : Int) : Bool :=
  decide (now - give ≤ felt ∧ felt ≤ now + give)

def bit (b : Bool) : Int := if b then 1 else 0

def result (now want low high pace felt give force : Int) (holding : Bool) : List (String × Value) :=
  let holds := holding && near now felt give
  [("now", .int (if holds then toward now (within low high want) pace else now)),
   ("force", .int (if holds then force else 0)),
   ("holding", .int (bit holds))]

def spec (p : Program) : Prop :=
  p.params = ["now", "want", "low", "high", "pace", "felt", "give", "force", "holding"] ∧
  ∀ (now want low high pace felt give force : Int) (holding : Bool),
    low ≤ high → 0 ≤ pace → 0 ≤ give → 0 ≤ force →
    p.run [now, want, low, high, pace, felt, give, force, bit holding]
      = result now want low high pace felt give force holding

end Gen.Specs.MotionStep
