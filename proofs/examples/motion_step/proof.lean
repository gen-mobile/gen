open Gen.Specs.MotionStep in
theorem cell_correct : Gen.Specs.MotionStep.spec cell := by
  refine ⟨rfl, fun now want low high pace felt give force holding _ _ _ _ => ?_⟩
  cases holding <;>
    simp [cell, Program.run, Field.eval, Expr.eval, result, bit, near, toward, within] <;>
    (repeat' constructor) <;> (repeat' split) <;> omega
