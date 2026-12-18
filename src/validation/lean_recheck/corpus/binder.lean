theorem binderPositive :
    (fun (x : Nat) => fun (_ : Nat) => fun (x : Nat) => x) 1 2 3 = 3 := rfl
