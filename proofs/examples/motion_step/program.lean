  { params := ["now", "want", "low", "high", "pace", "felt", "give", "force", "holding"],
    fields :=
      let holds := fun (a b : Expr) =>
        Expr.ite (.arg 8) (.ite (.lt (.arg 5) (.sub (.arg 0) (.arg 6))) b
          (.ite (.lt (.add (.arg 0) (.arg 6)) (.arg 5)) b a)) b
      let goal : Expr := .ite (.lt (.arg 1) (.arg 2)) (.arg 2) (.ite (.lt (.arg 3) (.arg 1)) (.arg 3) (.arg 1))
      [("now", .int (holds
         (.ite (.lt (.add (.arg 0) (.arg 4)) goal) (.add (.arg 0) (.arg 4))
           (.ite (.lt goal (.sub (.arg 0) (.arg 4))) (.sub (.arg 0) (.arg 4)) goal)) (.arg 0))),
       ("force", .int (holds (.arg 7) (.lit 0))),
       ("holding", .int (holds (.lit 1) (.lit 0)))] }
