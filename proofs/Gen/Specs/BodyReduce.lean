import Gen.Cell
-- function: body#reduce
-- description: One minute of body signals into named states. Internal to gen: only its anticipation calls it (docs/anticipation.md). Args: {"slept", "awake", "racing": what it returned for the minute before, "bpm": integer, "still": 0|1, "asleep": 0|1}. Result: {"slept", "awake", "racing": integers to hand back with the next minute, "shortNight": 0, or the hours slept in a night that was too short, "racingHeart": 0|1}.

/-!
# Spec: `body#reduce` (trusted)

What gen may learn from a stream of heart rate and sleep, and nothing else
(docs/anticipation.md, rule 8). The Cell sees one minute at a time and
carries three counts from each minute to the next; this file says what
those counts and the two states mean for the whole history of minutes,
newest first.

- **Short night**: reported once, in the 30th minute in a row awake, if the
  night before held at least 2 and less than 5 hours of sleep. The report
  is the whole hours only.
- **Racing heart**: reported once, in the 10th minute in a row of 120 beats
  or more while awake and still.

gen starts a history when it first sees the body, and starts a new one
after a minute nobody measured. It cannot know how long the user had slept
before, so that counts as a full night: a night whose start gen missed is
never called short.
-/

namespace Gen.Specs.BodyReduce

structure Minute where
  bpm : Int
  still : Bool
  asleep : Bool

/-- Minutes in a row awake, up to now. -/
def awake : List Minute → Nat
  | [] => 0
  | m :: before => if m.asleep then 0 else awake before + 1

/-- Minutes asleep in this night, or in the last one while awake. Less
than 30 minutes awake do not end a night. -/
def slept : List Minute → Nat
  | [] => 300
  | m :: before =>
    if m.asleep then (if 30 ≤ awake before then 1 else slept before + 1)
    else slept before

/-- Minutes in a row with a racing heart, up to now. -/
def racing : List Minute → Nat
  | [] => 0
  | m :: before =>
    if 120 ≤ m.bpm ∧ m.still = true ∧ m.asleep = false then racing before + 1 else 0

/-- The hours of a night that was too short, in the minute gen says so. -/
def shortNight (h : List Minute) : Int :=
  if awake h = 30 ∧ 120 ≤ slept h ∧ slept h < 300 then (slept h / 60 : Nat) else 0

def racingHeart (h : List Minute) : Int :=
  if racing h = 10 then 1 else 0

def bit (b : Bool) : Int := if b then 1 else 0

/-- What the Cell must return after the minutes `h`. -/
def result (h : List Minute) : List (String × Value) :=
  [("slept", .int (slept h)), ("awake", .int (awake h)), ("racing", .int (racing h)),
   ("shortNight", .int (shortNight h)), ("racingHeart", .int (racingHeart h))]

def spec (p : Program) : Prop :=
  p.params = ["slept", "awake", "racing", "bpm", "still", "asleep"] ∧
  ∀ (m : Minute) (before : List Minute),
    p.run [slept before, awake before, racing before, m.bpm, bit m.still, bit m.asleep]
      = result (m :: before)

end Gen.Specs.BodyReduce
