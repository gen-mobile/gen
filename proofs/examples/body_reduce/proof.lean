open Gen.Specs.BodyReduce in
theorem cell_correct : Gen.Specs.BodyReduce.spec cell := by
  refine ⟨rfl, fun m before => ?_⟩
  obtain ⟨bpm, still, asleep⟩ := m
  cases asleep <;> cases still <;>
    simp [cell, Program.run, Field.eval, Expr.eval, result, bit, slept, awake, racing, shortNight, racingHeart] <;>
    (repeat' constructor) <;> (repeat' split) <;> omega
