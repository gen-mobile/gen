import Gen.Specs.BodyReduce

/-!
# What `body#reduce` tells gen, for a whole stream

The spec is about one minute. These theorems follow from it for any Cell
that meets it, so they hold for whichever Cell a model writes:

- `feed_correct`: fed minute by minute from gen's start values, the Cell
  reports exactly what the spec says about the whole history.
- `only_eight`: after any history, what leaves the reducer for a model is one
  of eight answers. No heart rate and no time of falling asleep is in it.
- `short_night_is_real`: when it reports a short night, the user was awake
  for exactly the last 30 minutes, and before that slept as little as it says since
  they were last awake for 30 minutes. It never reports a night whose start
  gen did not see.
-/

namespace Gen.Body
open Gen Gen.Specs.BodyReduce

/-- The integer in the field `name`, as the kernel reads it. -/
def field (out : List (String × Value)) (name : String) : Int :=
  match out.lookup name with
  | some (.int n) => n
  | _ => 0

/-- The kernel's loop (`kernel/src/body.rs`): start at 300, 0, 0, and hand
the Cell its own three counts with each new minute. -/
def feed (p : Program) : List Minute → List (String × Value)
  | [] => [("slept", .int 300), ("awake", .int 0), ("racing", .int 0)]
  | m :: before =>
    let last := feed p before
    p.run [field last "slept", field last "awake", field last "racing", m.bpm, bit m.still, bit m.asleep]

theorem feed_counts (p : Program) (hp : spec p) (h : List Minute) :
    field (feed p h) "slept" = slept h ∧ field (feed p h) "awake" = awake h ∧
      field (feed p h) "racing" = racing h := by
  induction h with
  | nil => exact ⟨rfl, rfl, rfl⟩
  | cons m before ih =>
    obtain ⟨h1, h2, h3⟩ := ih
    simp only [feed, h1, h2, h3, hp.2 m before]
    exact ⟨rfl, rfl, rfl⟩

theorem feed_correct (p : Program) (hp : spec p) (m : Minute) (before : List Minute) :
    feed p (m :: before) = result (m :: before) := by
  obtain ⟨h1, h2, h3⟩ := feed_counts p hp before
  simp only [feed, h1, h2, h3, hp.2 m before]

theorem only_eight (h : List Minute) :
    shortNight h ∈ [0, 2, 3, 4] ∧ racingHeart h ∈ [0, 1] := by
  constructor
  · unfold shortNight
    split
    · have : slept h / 60 = 2 ∨ slept h / 60 = 3 ∨ slept h / 60 = 4 := by omega
      rcases this with e | e | e <;> simp [e]
    · simp
  · unfold racingHeart
    split <;> simp

/-- Minutes asleep among `h`. -/
def asleepIn (h : List Minute) : Nat := (h.filter (·.asleep)).length

/-- Less than a full night was counted from its start: the minutes split
into the night and, before it, a time awake of 30 minutes or more. -/
theorem night_has_a_start (h : List Minute) (hs : slept h < 300) :
    ∃ night before, h = night ++ before ∧ 30 ≤ awake before ∧ asleepIn night = slept h := by
  induction h with
  | nil => simp [slept] at hs
  | cons m rest ih =>
    cases hm : m.asleep with
    | false =>
      have e : slept (m :: rest) = slept rest := by simp [slept, hm]
      obtain ⟨night, before, h1, h2, h3⟩ := ih (by omega)
      exact ⟨m :: night, before, by simp [h1], h2, by simp [asleepIn, hm, e] at *; exact h3⟩
    | true =>
      by_cases ha : 30 ≤ awake rest
      · exact ⟨[m], rest, rfl, ha, by simp [asleepIn, slept, hm, ha]⟩
      · have e : slept (m :: rest) = slept rest + 1 := by simp [slept, hm, ha]
        obtain ⟨night, before, h1, h2, h3⟩ := ih (by omega)
        exact ⟨m :: night, before, by simp [h1], h2, by simp [asleepIn, hm, e] at *; exact h3⟩

theorem short_night_is_real (h : List Minute) (hr : shortNight h ≠ 0) :
    awake h = 30 ∧ ∃ night before, h = night ++ before ∧ 30 ≤ awake before ∧
      shortNight h = (asleepIn night / 60 : Nat) ∧ 120 ≤ asleepIn night ∧ asleepIn night < 300 := by
  unfold shortNight at *
  split at hr
  · rename_i c
    obtain ⟨night, before, h1, h2, h3⟩ := night_has_a_start h c.2.2
    exact ⟨c.1, night, before, h1, h2, by simp [c, h3], by omega, by omega⟩
  · exact absurd rfl hr

end Gen.Body
