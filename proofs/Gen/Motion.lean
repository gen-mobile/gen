import Gen.Specs.MotionStep

/-!
# What `motion#step` does to a joint, over a whole movement

The spec is about one step. These theorems follow from it for any Cell that
meets it, whatever the model asks for (`want`) and whatever the body does
(`felt`) at every step:

- `stays_in_range`: no command is ever outside the joint's range.
- `never_fast`: no command is more than `pace` from the one before.
- `never_strong`: the force allowed is the joint's limit or nothing.
- `lets_go_for_good`: once the joint was held back, the force is 0 from that
  very step to the end of the movement.
- `arrives`: if nothing holds it back, the joint gets where it was asked to
  go (the nearest angle in its range) in the steps the distance takes.
-/

namespace Gen.Motion
open Gen Gen.Specs.MotionStep

/-- What is fixed for a joint during a movement. -/
structure Joint where
  low : Int
  high : Int
  pace : Int
  give : Int
  force : Int
  range : low ≤ high
  pace_nonneg : 0 ≤ pace
  give_nonneg : 0 ≤ give
  force_nonneg : 0 ≤ force

/-- One step: what was asked for, and where the joint was. -/
structure Step where
  want : Int
  felt : Int

/-- The integer in the field `name`, as the kernel reads it. -/
def field (out : List (String × Value)) (name : String) : Int :=
  match out.lookup name with
  | some (.int n) => n
  | _ => 0

/-- The kernel's loop (`kernel/src/motion.rs`): start where the joint is,
holding, and hand the Cell its own `now` and `holding` with each new step.
Steps are newest first. -/
def drive (p : Program) (j : Joint) (start : Int) : List Step → List (String × Value)
  | [] => [("now", .int start), ("force", .int 0), ("holding", .int 1)]
  | s :: before =>
    let last := drive p j start before
    p.run [field last "now", s.want, j.low, j.high, j.pace, s.felt, j.give, j.force, field last "holding"]

/-- The command and whether gen holds the joint, by the spec alone. -/
def state (j : Joint) (start : Int) : List Step → Int × Bool
  | [] => (start, true)
  | s :: before =>
    let (now, holding) := state j start before
    let holds := holding && near now s.felt j.give
    (if holds then toward now (within j.low j.high s.want) j.pace else now, holds)

theorem drive_state (p : Program) (hp : spec p) (j : Joint) (start : Int) (h : List Step) :
    field (drive p j start h) "now" = (state j start h).1 ∧
      field (drive p j start h) "holding" = bit (state j start h).2 ∧
      field (drive p j start h) "force" = if h ≠ [] ∧ (state j start h).2 then j.force else 0 := by
  induction h with
  | nil => exact ⟨rfl, rfl, rfl⟩
  | cons s before ih =>
    obtain ⟨h1, h2, _⟩ := ih
    simp only [drive, h1, h2,
      hp.2 _ _ _ _ _ _ _ _ _ j.range j.pace_nonneg j.give_nonneg j.force_nonneg]
    refine ⟨rfl, rfl, ?_⟩
    simp [field, result, List.lookup, state]

theorem stays_in_range (p : Program) (hp : spec p) (j : Joint) (start : Int)
    (hs : j.low ≤ start ∧ start ≤ j.high) (h : List Step) :
    j.low ≤ field (drive p j start h) "now" ∧ field (drive p j start h) "now" ≤ j.high := by
  rw [(drive_state p hp j start h).1]
  induction h with
  | nil => exact hs
  | cons s before ih =>
    have r := j.range
    have q := j.pace_nonneg
    simp only [state]
    split
    · unfold toward within
      repeat' split
      all_goals omega
    · exact ih

theorem never_fast (p : Program) (hp : spec p) (j : Joint) (start : Int)
    (s : Step) (before : List Step) :
    field (drive p j start (s :: before)) "now" ≤ field (drive p j start before) "now" + j.pace ∧
      field (drive p j start before) "now" - j.pace ≤ field (drive p j start (s :: before)) "now" := by
  have q := j.pace_nonneg
  rw [(drive_state p hp j start _).1, (drive_state p hp j start _).1]
  simp only [state]
  split
  · unfold toward
    repeat' split
    all_goals omega
  · omega

theorem never_strong (p : Program) (hp : spec p) (j : Joint) (start : Int) (h : List Step) :
    field (drive p j start h) "force" = 0 ∨ field (drive p j start h) "force" = j.force := by
  rw [(drive_state p hp j start h).2.2]
  split <;> simp

/-- `s` is the step at which the joint was held back, `after` all later ones. -/
theorem lets_go_for_good (p : Program) (hp : spec p) (j : Joint) (start : Int)
    (after : List Step) (s : Step) (before : List Step)
    (held : near (field (drive p j start before) "now") s.felt j.give = false) :
    field (drive p j start (after ++ s :: before)) "force" = 0 := by
  rw [(drive_state p hp j start before).1] at held
  have gone : (state j start (after ++ s :: before)).2 = false := by
    induction after with
    | nil => simp [state, held]
    | cons a rest ih => simp [state, ih]
  rw [(drive_state p hp j start _).2.2]
  simp [gone]

/-- Every step asked for `want` and found the joint where it should be. -/
def unhindered (j : Joint) (start want : Int) : List Step → Prop
  | [] => True
  | s :: before => s.want = want ∧ near (state j start before).1 s.felt j.give = true ∧ unhindered j start want before

theorem arrives (p : Program) (hp : spec p) (j : Joint) (start want : Int) (h : List Step)
    (free : unhindered j start want h)
    (up : within j.low j.high want - start ≤ h.length * j.pace)
    (down : start - within j.low j.high want ≤ h.length * j.pace) :
    field (drive p j start h) "now" = within j.low j.high want := by
  rw [(drive_state p hp j start h).1]
  have q := j.pace_nonneg
  -- After every step the joint is still held, and what is left of the way
  -- is what the steps so far did not cover.
  have key : ∀ h, unhindered j start want h → (state j start h).2 = true ∧
      ((state j start h).1 = within j.low j.high want ∨
       (state j start h).1 = start + h.length * j.pace ∧ (state j start h).1 < within j.low j.high want ∨
       (state j start h).1 = start - h.length * j.pace ∧ within j.low j.high want < (state j start h).1) := by
    intro h
    induction h with
    | nil => refine fun _ => ⟨rfl, ?_⟩; simp only [state, List.length_nil, Int.natCast_zero, Int.zero_mul]; omega
    | cons s before ih =>
      intro ⟨hw, hn, hb⟩
      obtain ⟨held, at_⟩ := ih hb
      have e : ((before.length + 1 : Nat) : Int) * j.pace = before.length * j.pace + j.pace := by
        rw [Int.natCast_add, Int.add_mul]; simp
      simp only [state, held, hn, hw, List.length_cons, e, Bool.and_self, ite_true, true_and]
      generalize within j.low j.high want = goal at *
      generalize (before.length : Int) * j.pace = way at *
      unfold toward
      repeat' split
      all_goals omega
  have := (key h free).2
  omega

end Gen.Motion
