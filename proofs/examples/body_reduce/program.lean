  { params := ["slept", "awake", "racing", "bpm", "still", "asleep"],
    fields :=
      [("slept", .int (.ite (.arg 5) (.ite (.lt (.arg 1) (.lit 30)) (.add (.arg 0) (.lit 1)) (.lit 1)) (.arg 0))),
       ("awake", .int (.ite (.arg 5) (.lit 0) (.add (.arg 1) (.lit 1)))),
       ("racing", .int (.ite (.arg 5) (.lit 0)
         (.ite (.arg 4) (.ite (.lt (.arg 3) (.lit 120)) (.lit 0) (.add (.arg 2) (.lit 1))) (.lit 0)))),
       ("shortNight", .int (.ite (.arg 5) (.lit 0)
         (.ite (.eq (.arg 1) (.lit 29))
           (.ite (.lt (.arg 0) (.lit 120)) (.lit 0)
             (.ite (.lt (.arg 0) (.lit 300)) (.div (.arg 0) (.lit 60)) (.lit 0))) (.lit 0)))),
       ("racingHeart", .int (.ite (.arg 5) (.lit 0)
         (.ite (.arg 4) (.ite (.lt (.arg 3) (.lit 120)) (.lit 0) (.eq (.arg 2) (.lit 9))) (.lit 0))))] }
