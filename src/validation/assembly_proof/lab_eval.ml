    (* Fixed case semantics. Changes need review and a new evidence identity. *)
    let lab_op_INDUCTION,lab_op_RECURSION = define_type
     "lab_op = LabAdd | LabSub | LabMul | LabXor | LabAnd | LabOr |
               LabShl | LabShr | LabSignedShr | LabRotateLeft";;
    let lab_condition_INDUCTION,lab_condition_RECURSION = define_type
     "lab_condition = LabEqual | LabUnsignedLess | LabSignedLess";;
    let lab_step_INDUCTION,lab_step_RECURSION = define_type
     "lab_step = LabScalar lab_op num |
                 LabBranch lab_condition num lab_op lab_op num |
                 LabLoop num lab_op num | LabLoad num | LabStore num |
                 LabSwitch ((num # lab_op # num) list) (lab_op # num)";;
    let lab_program_INDUCTION,lab_program_RECURSION = define_type
     "lab_program = LabProgram (int64 list) num (lab_step list)";;
    let lab_update = new_recursive_definition list_RECURSION
     `(lab_update i (value:int64) [] = []) /\
      (lab_update i value (CONS h t) =
        if i = 0 then CONS value t
        else CONS h (lab_update (i - 1) value t))`;;
    let lab_operation = new_recursive_definition lab_op_RECURSION
     `(lab_operation LabAdd (x:int64) y = word_add x y) /\
      (lab_operation LabSub x y = word_sub x y) /\
      (lab_operation LabMul x y = word_mul x y) /\
      (lab_operation LabXor x y = word_xor x y) /\
      (lab_operation LabAnd x y = word_and x y) /\
      (lab_operation LabOr x y = word_or x y) /\
      (lab_operation LabShl x y = word_shl x (val y MOD 64)) /\
      (lab_operation LabShr x y = word_ushr x (val y MOD 64)) /\
      (lab_operation LabSignedShr x y = word_ishr x (val y MOD 64)) /\
      (lab_operation LabRotateLeft x y = word_rol x (val y MOD 64))`;;
    let lab_switch = new_recursive_definition list_RECURSION
     `(lab_switch [] (lab_fallback:lab_op#num) (x:int64) y =
        lab_operation (FST lab_fallback) x (word_xor y (word(SND lab_fallback)))) /\
      (lab_switch (CONS lab_entry lab_tail) lab_fallback x y =
        if x = word(FST lab_entry) then
          lab_operation (FST(SND lab_entry)) x
            (word_xor y (word(SND(SND lab_entry))))
        else lab_switch lab_tail lab_fallback x y)`;;
    let lab_test = new_recursive_definition lab_condition_RECURSION
     `(lab_test LabEqual (x:int64) y <=> x = y) /\
      (lab_test LabUnsignedLess x y <=> val x < val y) /\
      (lab_test LabSignedLess x y <=> ival x < ival y)`;;
    let lab_iter = new_recursive_definition num_RECURSION
     `(lab_iter op immediate y 0 (x:int64) = x) /\
      (lab_iter op immediate y (SUC n) x =
        lab_operation op (lab_iter op immediate y n x)
          (word_xor (word_xor y (word immediate)) (word n)))`;;
    let lab_scan = new_recursive_definition num_RECURSION
     `(lab_scan op immediate y 0 count (x:int64) = x) /\
      (lab_scan op immediate y (SUC n) count x =
        if n < count then
          lab_operation op (lab_scan op immediate y n count x)
            (word_xor (word_xor y (word immediate)) (word n))
        else lab_scan op immediate y n count x)`;;
    let LAB_SCAN_FULL = prove
     (`!n count op immediate y x. n <= count ==>
         lab_scan op immediate y n count x = lab_iter op immediate y n x`,
      INDUCT_TAC THEN REPEAT GEN_TAC THENL
       [REWRITE_TAC[lab_scan; lab_iter];
        DISCH_TAC THEN
        SUBGOAL_THEN `n < count /\ n <= count` STRIP_ASSUME_TAC THENL
         [ASM_ARITH_TAC; ASM_SIMP_TAC[lab_scan; lab_iter]]]);;
    let LAB_SCAN_SATURATED = prove
     (`!n count op immediate y x. count <= n ==>
         lab_scan op immediate y n count x = lab_iter op immediate y count x`,
      INDUCT_TAC THEN REPEAT GEN_TAC THENL
       [DISCH_TAC THEN SUBGOAL_THEN `count = 0` SUBST1_TAC THENL
         [ASM_ARITH_TAC; REWRITE_TAC[lab_scan; lab_iter]];
        DISCH_TAC THEN ASM_CASES_TAC `count <= n` THENL
         [SUBGOAL_THEN `~(n < count)` ASSUME_TAC THENL
           [ASM_ARITH_TAC; ASM_SIMP_TAC[lab_scan]];
          SUBGOAL_THEN `count = SUC n` SUBST_ALL_TAC THENL
           [ASM_ARITH_TAC;
            REWRITE_TAC[lab_scan; lab_iter; ARITH_RULE `n < SUC n`] THEN
            SIMP_TAC[LAB_SCAN_FULL; ARITH_RULE `n <= SUC n`]]]]);;
    let lab_step = new_recursive_definition lab_step_RECURSION
     `(lab_step (LabScalar op immediate) input (state:int64#int64 list) y =
        (lab_operation op (FST state) (word_xor y (word immediate)),SND state)) /\
      (lab_step (LabBranch condition pivot then_op else_op immediate) input state y =
        ((if lab_test condition (FST state) (word_xor y (word pivot)) then
          lab_operation then_op (FST state) (word_xor y (word immediate))
        else lab_operation else_op (FST state) (word_xor y (word immediate))),SND state)) /\
      (lab_step (LabLoop limit op immediate) input state y =
        (lab_scan op immediate y limit (val y MOD (limit + 1)) (FST state),SND state)) /\
      (lab_step (LabLoad i) input state y = (EL i input,SND state)) /\
      (lab_step (LabStore i) input state y =
        (FST state,lab_update i (FST state) (SND state))) /\
      (lab_step (LabSwitch lab_arms lab_fallback) input state y =
        (lab_switch lab_arms lab_fallback (FST state) y,SND state))`;;
    let lab_step_pair_rules = map (fun th ->
      let th = SPEC_ALL th in
      let state = el 2 (snd(strip_comb(lhs(concl th)))) in
      GEN_ALL(REWRITE_RULE[FST;SND]
        (INST [`((lab_value:int64),(lab_output:int64 list))`,state] th)))
      (CONJUNCTS lab_step);;
    let LAB_LOOP_EXACT = prove
     (`!limit op immediate input state y.
       lab_step (LabLoop limit op immediate) input state y =
       (lab_iter op immediate y (val y MOD (limit + 1)) (FST state),SND state)`,
      REPEAT GEN_TAC THEN REWRITE_TAC[lab_step;PAIR_EQ] THEN
      MATCH_MP_TAC LAB_SCAN_SATURATED THEN
      REWRITE_TAC[ARITH_RULE `m <= n <=> m < n + 1`;MOD_LT_EQ_LT] THEN ARITH_TAC);;
    let LAB_LOOP_EXACT_PAIR = prove
     (`!limit op immediate input lab_value lab_output y.
       lab_step (LabLoop limit op immediate) input (lab_value,lab_output) y =
       (lab_iter op immediate y (val y MOD (limit + 1)) lab_value,lab_output)`,
      REWRITE_TAC[LAB_LOOP_EXACT;FST;SND]);;
    let lab_steps = new_recursive_definition list_RECURSION
     `(lab_steps [] input (state:int64#int64 list) y = state) /\
      (lab_steps (CONS h t) input state y =
        lab_steps t input (lab_step h input state y) y)`;;
    let lab_eval = new_recursive_definition lab_program_RECURSION
     `lab_eval (LabProgram input output_len lab_instructions) (x:int64) (y:int64) =
       word_xor (FST(lab_steps lab_instructions input (x,REPLICATE output_len (word 0)) y))
         (word_rol y 17)`;;
    let lab_eval_output = new_recursive_definition lab_program_RECURSION
     `lab_eval_output (LabProgram input output_len lab_instructions) (x:int64) (y:int64) =
       SND(lab_steps lab_instructions input (x,REPLICATE output_len (word 0)) y)`;;
    let lab_step_bounds = new_recursive_definition lab_step_RECURSION
     `(lab_step_bounds input_len output_len (LabScalar op immediate) <=> T) /\
      (lab_step_bounds input_len output_len (LabBranch c p a b immediate) <=> T) /\
      (lab_step_bounds input_len output_len (LabLoop n op immediate) <=> n <= 32) /\
      (lab_step_bounds input_len output_len (LabLoad i) <=> i < input_len) /\
      (lab_step_bounds input_len output_len (LabStore i) <=> i < output_len) /\
      (lab_step_bounds input_len output_len (LabSwitch lab_arms lab_fallback) <=>
        LENGTH lab_arms <= 32 /\
        ALL (\lab_entry. FST lab_entry < 2 EXP 64) lab_arms /\
        PAIRWISE (\a b. ~(FST a = FST b)) lab_arms)`;;
    let lab_well_formed = new_recursive_definition lab_program_RECURSION
     `lab_well_formed (LabProgram input output_len lab_instructions) <=>
       LENGTH input <= 16 /\ output_len <= 16 /\
       ALL (lab_step_bounds (LENGTH input) output_len) lab_instructions`;;
    let lab_scan_rewrites = CONJUNCT1 lab_scan ::
      map (fun n -> CONV_RULE NUM_REDUCE_CONV
        (SPEC (mk_small_numeral n) (GEN `n:num` (CONJUNCT2 lab_scan)))) (0--31);;
    let lab_index_rewrites = CONJUNCT1 EL ::
      map (fun n -> CONV_RULE NUM_REDUCE_CONV
        (SPEC (mk_small_numeral n) (GEN `n:num` (CONJUNCT2 EL)))) (0--14);;
    let lab_replicate_rewrites = CONJUNCT1 REPLICATE ::
      map (fun n -> CONV_RULE NUM_REDUCE_CONV
        (SPEC (mk_small_numeral n) (GEN `n:num` (CONJUNCT2 REPLICATE)))) (0--15);;
    let LAB_FST_COND = prove
     (`!p (lab_then:int64#int64 list) lab_else.
       FST(if p then lab_then else lab_else) =
       if p then FST lab_then else FST lab_else`,
      REPEAT GEN_TAC THEN COND_CASES_TAC THEN ASM_REWRITE_TAC[]);;
    let LAB_SND_COND = prove
     (`!p (lab_then:int64#int64 list) lab_else.
       SND(if p then lab_then else lab_else) =
       if p then SND lab_then else SND lab_else`,
      REPEAT GEN_TAC THEN COND_CASES_TAC THEN ASM_REWRITE_TAC[]);;
    let lab_evaluation_rules =
      [lab_eval;lab_eval_output;lab_steps;lab_test;lab_operation;lab_switch;
       lab_update;HD;TL;FST;SND;LET_DEF;LET_END_DEF] @
      lab_step_pair_rules @ lab_index_rewrites @ lab_replicate_rewrites;;
    let lab_equivalence_rules = [LAB_FST_COND;LAB_SND_COND] @ lab_evaluation_rules;;
    let lab_semantics_rules = lab_evaluation_rules @ lab_scan_rewrites;;
    let lab_recursive_rules =
      [lab_eval;lab_eval_output;lab_steps;LAB_LOOP_EXACT_PAIR;lab_test;lab_operation;
       lab_switch;lab_update;HD;TL;FST;SND;LAB_FST_COND;LAB_SND_COND;LET_DEF;LET_END_DEF] @
      lab_index_rewrites @ lab_replicate_rewrites @
      map (fun n -> el n lab_step_pair_rules) [0;1;3;4;5];;
    let LAB_CONTRACT_COMPOSE = prove
     (`!step pre post frame property.
        ensures step pre post frame /\ (!s. post s ==> property s)
        ==> ensures step pre property frame`,
      MESON_TAC[ENSURES_POSTCONDITION_THM]);;
