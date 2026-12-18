module {
  hw.module @handshake_buffer_in_none_out_none_2slots_seq_1ins_1outs_ctrl(in %in0 : i0, in %in0_valid : i1, in %clock : i1, in %reset : i1, in %out0_ready : i1, out in0_ready : i1, out out0 : i0, out out0_valid : i1) {
    %true = hw.constant true
    %valid0_reg = sv.reg sym @valid0_reg : !hw.inout<i1> 
    %0 = sv.read_inout %valid0_reg : !hw.inout<i1>
    %1 = comb.xor %0, %true : i1
    %2 = comb.xor %5, %true : i1
    %3 = comb.or %1, %2 : i1
    %data0_reg = sv.reg sym @data0_reg : !hw.inout<i0> 
    %4 = sv.read_inout %data0_reg : !hw.inout<i0>
    %ready0_reg = sv.reg sym @ready0_reg : !hw.inout<i1> 
    %5 = sv.read_inout %ready0_reg : !hw.inout<i1>
    %ctrl_data0_reg = sv.reg sym @ctrl_data0_reg : !hw.inout<i0> 
    %valid1_reg = sv.reg sym @valid1_reg : !hw.inout<i1> 
    %6 = sv.read_inout %valid1_reg : !hw.inout<i1>
    %7 = comb.xor %6, %true : i1
    %8 = comb.xor %11, %true : i1
    %9 = comb.or %7, %8 : i1
    %data1_reg = sv.reg sym @data1_reg : !hw.inout<i0> 
    %10 = sv.read_inout %data1_reg : !hw.inout<i0>
    %ready1_reg = sv.reg sym @ready1_reg : !hw.inout<i1> 
    %11 = sv.read_inout %ready1_reg : !hw.inout<i1>
    %12 = comb.mux %11, %11, %6 : i1
    %ctrl_data1_reg = sv.reg sym @ctrl_data1_reg : !hw.inout<i0> 
    %13 = sv.read_inout %ctrl_data1_reg : !hw.inout<i0>
    sv.alwaysff(posedge %clock) {
      %true_0 = hw.constant true
      %c0_i0 = hw.constant 0 : i0
      %15 = sv.read_inout %valid0_reg : !hw.inout<i1>
      %16 = sv.read_inout %data0_reg : !hw.inout<i0>
      %17 = sv.read_inout %ready0_reg : !hw.inout<i1>
      %18 = comb.xor %9, %true_0 : i1
      %true_1 = hw.constant true
      %19 = comb.xor %17, %true_1 : i1
      %20 = comb.and %18, %19 : i1
      %21 = comb.and %9, %17 : i1
      %22 = sv.read_inout %ctrl_data0_reg : !hw.inout<i0>
      %23 = sv.read_inout %valid1_reg : !hw.inout<i1>
      %24 = sv.read_inout %data1_reg : !hw.inout<i0>
      %25 = sv.read_inout %ready1_reg : !hw.inout<i1>
      %26 = comb.xor %out0_ready, %true_0 : i1
      %true_2 = hw.constant true
      %27 = comb.xor %25, %true_2 : i1
      %28 = comb.and %26, %27 : i1
      %29 = comb.and %out0_ready, %25 : i1
      %30 = sv.read_inout %ctrl_data1_reg : !hw.inout<i0>
      %31 = comb.mux %3, %in0_valid, %15 : i1
      sv.passign %valid0_reg, %31 : i1
      %32 = comb.mux %3, %in0, %4 : i0
      sv.passign %data0_reg, %32 : i0
      %33 = comb.xor %21, %true_0 : i1
      %34 = comb.mux %20, %15, %17 : i1
      %35 = comb.and %33, %34 : i1
      sv.passign %ready0_reg, %35 : i1
      %36 = comb.mux %20, %16, %22 : i0
      %37 = comb.mux %21, %c0_i0, %36 : i0
      sv.passign %ctrl_data0_reg, %37 : i0
      %38 = comb.mux %17, %17, %15 : i1
      %39 = comb.mux %9, %38, %23 : i1
      sv.passign %valid1_reg, %39 : i1
      %40 = comb.mux %17, %22, %16 : i0
      %41 = comb.mux %9, %40, %10 : i0
      sv.passign %data1_reg, %41 : i0
      %42 = comb.xor %29, %true_0 : i1
      %43 = comb.mux %28, %23, %25 : i1
      %44 = comb.and %42, %43 : i1
      sv.passign %ready1_reg, %44 : i1
      %45 = comb.mux %28, %24, %30 : i0
      %46 = comb.mux %29, %c0_i0, %45 : i0
      sv.passign %ctrl_data1_reg, %46 : i0
    }(syncreset : posedge %reset) {
      %false = hw.constant false
      %c0_i0 = hw.constant 0 : i0
      sv.passign %valid0_reg, %false : i1
      sv.passign %data0_reg, %c0_i0 : i0
      sv.passign %ready0_reg, %false : i1
      sv.passign %ctrl_data0_reg, %c0_i0 : i0
      sv.passign %valid1_reg, %false : i1
      sv.passign %data1_reg, %c0_i0 : i0
      sv.passign %ready1_reg, %false : i1
      sv.passign %ctrl_data1_reg, %c0_i0 : i0
    }
    %14 = comb.mux %11, %13, %10 : i0
    hw.output %3, %14, %12 : i1, i0, i1
  }
  hw.module @handshake_buffer_in_ui64_out_ui64_2slots_seq(in %in0 : i64, in %in0_valid : i1, in %clock : i1, in %reset : i1, in %out0_ready : i1, out in0_ready : i1, out out0 : i64, out out0_valid : i1) {
    %true = hw.constant true
    %valid0_reg = sv.reg sym @valid0_reg : !hw.inout<i1> 
    %0 = sv.read_inout %valid0_reg : !hw.inout<i1>
    %1 = comb.xor %0, %true : i1
    %2 = comb.xor %5, %true : i1
    %3 = comb.or %1, %2 : i1
    %data0_reg = sv.reg sym @data0_reg : !hw.inout<i64> 
    %4 = sv.read_inout %data0_reg : !hw.inout<i64>
    %ready0_reg = sv.reg sym @ready0_reg : !hw.inout<i1> 
    %5 = sv.read_inout %ready0_reg : !hw.inout<i1>
    %ctrl_data0_reg = sv.reg sym @ctrl_data0_reg : !hw.inout<i64> 
    %valid1_reg = sv.reg sym @valid1_reg : !hw.inout<i1> 
    %6 = sv.read_inout %valid1_reg : !hw.inout<i1>
    %7 = comb.xor %6, %true : i1
    %8 = comb.xor %11, %true : i1
    %9 = comb.or %7, %8 : i1
    %data1_reg = sv.reg sym @data1_reg : !hw.inout<i64> 
    %10 = sv.read_inout %data1_reg : !hw.inout<i64>
    %ready1_reg = sv.reg sym @ready1_reg : !hw.inout<i1> 
    %11 = sv.read_inout %ready1_reg : !hw.inout<i1>
    %12 = comb.mux %11, %11, %6 : i1
    %ctrl_data1_reg = sv.reg sym @ctrl_data1_reg : !hw.inout<i64> 
    %13 = sv.read_inout %ctrl_data1_reg : !hw.inout<i64>
    sv.alwaysff(posedge %clock) {
      %true_0 = hw.constant true
      %c0_i64 = hw.constant 0 : i64
      %15 = sv.read_inout %valid0_reg : !hw.inout<i1>
      %16 = sv.read_inout %data0_reg : !hw.inout<i64>
      %17 = sv.read_inout %ready0_reg : !hw.inout<i1>
      %18 = comb.xor %9, %true_0 : i1
      %true_1 = hw.constant true
      %19 = comb.xor %17, %true_1 : i1
      %20 = comb.and %18, %19 : i1
      %21 = comb.and %9, %17 : i1
      %22 = sv.read_inout %ctrl_data0_reg : !hw.inout<i64>
      %23 = sv.read_inout %valid1_reg : !hw.inout<i1>
      %24 = sv.read_inout %data1_reg : !hw.inout<i64>
      %25 = sv.read_inout %ready1_reg : !hw.inout<i1>
      %26 = comb.xor %out0_ready, %true_0 : i1
      %true_2 = hw.constant true
      %27 = comb.xor %25, %true_2 : i1
      %28 = comb.and %26, %27 : i1
      %29 = comb.and %out0_ready, %25 : i1
      %30 = sv.read_inout %ctrl_data1_reg : !hw.inout<i64>
      %31 = comb.mux %3, %in0_valid, %15 : i1
      sv.passign %valid0_reg, %31 : i1
      %32 = comb.mux %3, %in0, %4 : i64
      sv.passign %data0_reg, %32 : i64
      %33 = comb.xor %21, %true_0 : i1
      %34 = comb.mux %20, %15, %17 : i1
      %35 = comb.and %33, %34 : i1
      sv.passign %ready0_reg, %35 : i1
      %36 = comb.mux %20, %16, %22 : i64
      %37 = comb.mux %21, %c0_i64, %36 : i64
      sv.passign %ctrl_data0_reg, %37 : i64
      %38 = comb.mux %17, %17, %15 : i1
      %39 = comb.mux %9, %38, %23 : i1
      sv.passign %valid1_reg, %39 : i1
      %40 = comb.mux %17, %22, %16 : i64
      %41 = comb.mux %9, %40, %10 : i64
      sv.passign %data1_reg, %41 : i64
      %42 = comb.xor %29, %true_0 : i1
      %43 = comb.mux %28, %23, %25 : i1
      %44 = comb.and %42, %43 : i1
      sv.passign %ready1_reg, %44 : i1
      %45 = comb.mux %28, %24, %30 : i64
      %46 = comb.mux %29, %c0_i64, %45 : i64
      sv.passign %ctrl_data1_reg, %46 : i64
    }(syncreset : posedge %reset) {
      %false = hw.constant false
      %c0_i64 = hw.constant 0 : i64
      sv.passign %valid0_reg, %false : i1
      sv.passign %data0_reg, %c0_i64 : i64
      sv.passign %ready0_reg, %false : i1
      sv.passign %ctrl_data0_reg, %c0_i64 : i64
      sv.passign %valid1_reg, %false : i1
      sv.passign %data1_reg, %c0_i64 : i64
      sv.passign %ready1_reg, %false : i1
      sv.passign %ctrl_data1_reg, %c0_i64 : i64
    }
    %14 = comb.mux %11, %13, %10 : i64
    hw.output %3, %14, %12 : i1, i64, i1
  }
  hw.module @handshake_fork_in_none_out_none_none_1ins_2outs_ctrl(in %in0 : i0, in %in0_valid : i1, in %clock : i1, in %reset : i1, in %out0_ready : i1, in %out1_ready : i1, out in0_ready : i1, out out0 : i0, out out0_valid : i1, out out1 : i0, out out1_valid : i1) {
    %true = hw.constant true
    %emitted_0 = sv.reg sym @emitted_0 : !hw.inout<i1> 
    %0 = sv.read_inout %emitted_0 : !hw.inout<i1>
    %1 = comb.xor %0, %true : i1
    %2 = comb.and %1, %in0_valid : i1
    %3 = comb.and %out0_ready, %2 : i1
    %4 = comb.or %3, %0 {sv.namehint = "done0"} : i1
    %emitted_1 = sv.reg sym @emitted_1 : !hw.inout<i1> 
    %5 = sv.read_inout %emitted_1 : !hw.inout<i1>
    sv.alwaysff(posedge %clock) {
      %true_0 = hw.constant true
      %11 = comb.xor %10, %true_0 : i1
      %12 = comb.and %4, %11 : i1
      sv.passign %emitted_0, %12 : i1
      %13 = comb.xor %10, %true_0 : i1
      %14 = comb.and %9, %13 : i1
      sv.passign %emitted_1, %14 : i1
    }(syncreset : posedge %reset) {
      %false = hw.constant false
      sv.passign %emitted_0, %false : i1
      sv.passign %emitted_1, %false : i1
    }
    %6 = comb.xor %5, %true : i1
    %7 = comb.and %6, %in0_valid : i1
    %8 = comb.and %out1_ready, %7 : i1
    %9 = comb.or %8, %5 {sv.namehint = "done1"} : i1
    %10 = comb.and %4, %9 {sv.namehint = "allDone"} : i1
    hw.output %10, %in0, %2, %in0, %7 : i1, i0, i1, i0, i1
  }
  hw.module @handshake_constant_c63_in_none_out_ui64(in %ctrl : i0, in %ctrl_valid : i1, in %out0_ready : i1, out ctrl_ready : i1, out out0 : i64, out out0_valid : i1) {
    %c63_i64 = hw.constant 63 : i64
    hw.output %out0_ready, %c63_i64, %ctrl_valid : i1, i64, i1
  }
  hw.module @arith_andi_in_ui64_ui64_out_ui64(in %in0 : i64, in %in0_valid : i1, in %in1 : i64, in %in1_valid : i1, in %out0_ready : i1, out in0_ready : i1, out in1_ready : i1, out out0 : i64, out out0_valid : i1) {
    %0 = comb.and %in0_valid, %in1_valid : i1
    %1 = comb.and %out0_ready, %0 : i1
    %2 = comb.and %in0, %in1 : i64
    hw.output %1, %1, %2, %0 : i1, i1, i64, i1
  }
  hw.module @arith_shrsi_in_ui64_ui64_out_ui64(in %in0 : i64, in %in0_valid : i1, in %in1 : i64, in %in1_valid : i1, in %out0_ready : i1, out in0_ready : i1, out in1_ready : i1, out out0 : i64, out out0_valid : i1) {
    %0 = comb.and %in0_valid, %in1_valid : i1
    %1 = comb.and %out0_ready, %0 : i1
    %2 = comb.shrs %in0, %in1 : i64
    hw.output %1, %1, %2, %0 : i1, i1, i64, i1
  }
  hw.module @signed_scale(in %in0 : i64, in %in0_valid : i1, in %in1 : i64, in %in1_valid : i1, in %in2 : i0, in %in2_valid : i1, in %clock : i1, in %reset : i1, in %out0_ready : i1, in %out1_ready : i1, out in0_ready : i1, out in1_ready : i1, out in2_ready : i1, out out0 : i64, out out0_valid : i1, out out1 : i0, out out1_valid : i1) {
    %handshake_buffer0.in0_ready, %handshake_buffer0.out0, %handshake_buffer0.out0_valid = hw.instance "handshake_buffer0" @handshake_buffer_in_none_out_none_2slots_seq_1ins_1outs_ctrl(in0: %in2: i0, in0_valid: %in2_valid: i1, clock: %clock: i1, reset: %reset: i1, out0_ready: %handshake_fork0.in0_ready: i1) -> (in0_ready: i1, out0: i0, out0_valid: i1)
    %handshake_buffer1.in0_ready, %handshake_buffer1.out0, %handshake_buffer1.out0_valid = hw.instance "handshake_buffer1" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %in1: i64, in0_valid: %in1_valid: i1, clock: %clock: i1, reset: %reset: i1, out0_ready: %arith_andi0.in0_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    %handshake_buffer2.in0_ready, %handshake_buffer2.out0, %handshake_buffer2.out0_valid = hw.instance "handshake_buffer2" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %in0: i64, in0_valid: %in0_valid: i1, clock: %clock: i1, reset: %reset: i1, out0_ready: %arith_shrsi0.in0_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    %handshake_fork0.in0_ready, %handshake_fork0.out0, %handshake_fork0.out0_valid, %handshake_fork0.out1, %handshake_fork0.out1_valid = hw.instance "handshake_fork0" @handshake_fork_in_none_out_none_none_1ins_2outs_ctrl(in0: %handshake_buffer0.out0: i0, in0_valid: %handshake_buffer0.out0_valid: i1, clock: %clock: i1, reset: %reset: i1, out0_ready: %handshake_buffer4.in0_ready: i1, out1_ready: %handshake_buffer3.in0_ready: i1) -> (in0_ready: i1, out0: i0, out0_valid: i1, out1: i0, out1_valid: i1)
    %handshake_buffer3.in0_ready, %handshake_buffer3.out0, %handshake_buffer3.out0_valid = hw.instance "handshake_buffer3" @handshake_buffer_in_none_out_none_2slots_seq_1ins_1outs_ctrl(in0: %handshake_fork0.out1: i0, in0_valid: %handshake_fork0.out1_valid: i1, clock: %clock: i1, reset: %reset: i1, out0_ready: %handshake_constant0.ctrl_ready: i1) -> (in0_ready: i1, out0: i0, out0_valid: i1)
    %handshake_buffer4.in0_ready, %handshake_buffer4.out0, %handshake_buffer4.out0_valid = hw.instance "handshake_buffer4" @handshake_buffer_in_none_out_none_2slots_seq_1ins_1outs_ctrl(in0: %handshake_fork0.out0: i0, in0_valid: %handshake_fork0.out0_valid: i1, clock: %clock: i1, reset: %reset: i1, out0_ready: %out1_ready: i1) -> (in0_ready: i1, out0: i0, out0_valid: i1)
    %handshake_constant0.ctrl_ready, %handshake_constant0.out0, %handshake_constant0.out0_valid = hw.instance "handshake_constant0" @handshake_constant_c63_in_none_out_ui64(ctrl: %handshake_buffer3.out0: i0, ctrl_valid: %handshake_buffer3.out0_valid: i1, out0_ready: %handshake_buffer5.in0_ready: i1) -> (ctrl_ready: i1, out0: i64, out0_valid: i1)
    %handshake_buffer5.in0_ready, %handshake_buffer5.out0, %handshake_buffer5.out0_valid = hw.instance "handshake_buffer5" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %handshake_constant0.out0: i64, in0_valid: %handshake_constant0.out0_valid: i1, clock: %clock: i1, reset: %reset: i1, out0_ready: %arith_andi0.in1_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    %arith_andi0.in0_ready, %arith_andi0.in1_ready, %arith_andi0.out0, %arith_andi0.out0_valid = hw.instance "arith_andi0" @arith_andi_in_ui64_ui64_out_ui64(in0: %handshake_buffer1.out0: i64, in0_valid: %handshake_buffer1.out0_valid: i1, in1: %handshake_buffer5.out0: i64, in1_valid: %handshake_buffer5.out0_valid: i1, out0_ready: %handshake_buffer6.in0_ready: i1) -> (in0_ready: i1, in1_ready: i1, out0: i64, out0_valid: i1)
    %handshake_buffer6.in0_ready, %handshake_buffer6.out0, %handshake_buffer6.out0_valid = hw.instance "handshake_buffer6" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %arith_andi0.out0: i64, in0_valid: %arith_andi0.out0_valid: i1, clock: %clock: i1, reset: %reset: i1, out0_ready: %arith_shrsi0.in1_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    %arith_shrsi0.in0_ready, %arith_shrsi0.in1_ready, %arith_shrsi0.out0, %arith_shrsi0.out0_valid = hw.instance "arith_shrsi0" @arith_shrsi_in_ui64_ui64_out_ui64(in0: %handshake_buffer2.out0: i64, in0_valid: %handshake_buffer2.out0_valid: i1, in1: %handshake_buffer6.out0: i64, in1_valid: %handshake_buffer6.out0_valid: i1, out0_ready: %handshake_buffer7.in0_ready: i1) -> (in0_ready: i1, in1_ready: i1, out0: i64, out0_valid: i1)
    %handshake_buffer7.in0_ready, %handshake_buffer7.out0, %handshake_buffer7.out0_valid = hw.instance "handshake_buffer7" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %arith_shrsi0.out0: i64, in0_valid: %arith_shrsi0.out0_valid: i1, clock: %clock: i1, reset: %reset: i1, out0_ready: %out0_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    hw.output %handshake_buffer2.in0_ready, %handshake_buffer1.in0_ready, %handshake_buffer0.in0_ready, %handshake_buffer7.out0, %handshake_buffer7.out0_valid, %handshake_buffer4.out0, %handshake_buffer4.out0_valid : i1, i1, i1, i64, i1, i0, i1
  }
}
