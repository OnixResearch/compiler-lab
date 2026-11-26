module {
  hw.module @handshake_buffer_in_none_out_none_2slots_seq_1ins_1outs_ctrl(in %in0 : i0, in %in0_valid : i1, in %clock : !seq.clock, in %reset : i1, in %out0_ready : i1, out in0_ready : i1, out out0 : i0, out out0_valid : i1) {
    %true = hw.constant true
    %false = hw.constant false
    %c0_i0 = hw.constant 0 : i0
    %valid0_reg = seq.compreg sym @valid0_reg %2, %clock reset %reset, %false : i1  
    %0 = comb.xor %valid0_reg, %true : i1
    %1 = comb.or %0, %5 : i1
    %2 = comb.mux %1, %in0_valid, %valid0_reg : i1
    %3 = comb.mux %1, %in0, %data0_reg : i0
    %data0_reg = seq.compreg sym @data0_reg %3, %clock reset %reset, %c0_i0 : i0  
    %ready0_reg = seq.compreg sym @ready0_reg %11, %clock reset %reset, %false : i1  
    %4 = comb.mux %ready0_reg, %ready0_reg, %valid0_reg : i1
    %5 = comb.xor %ready0_reg, %true : i1
    %6 = comb.xor %16, %true : i1
    %7 = comb.and %6, %5 : i1
    %8 = comb.mux %7, %valid0_reg, %ready0_reg : i1
    %9 = comb.and %16, %ready0_reg : i1
    %10 = comb.xor %9, %true : i1
    %11 = comb.and %10, %8 : i1
    %ctrl_data0_reg = seq.compreg sym @ctrl_data0_reg %14, %clock reset %reset, %c0_i0 : i0  
    %12 = comb.mux %ready0_reg, %ctrl_data0_reg, %data0_reg : i0
    %13 = comb.mux %7, %data0_reg, %ctrl_data0_reg : i0
    %14 = comb.mux %9, %c0_i0, %13 : i0
    %valid1_reg = seq.compreg sym @valid1_reg %17, %clock reset %reset, %false : i1  
    %15 = comb.xor %valid1_reg, %true : i1
    %16 = comb.or %15, %20 : i1
    %17 = comb.mux %16, %4, %valid1_reg : i1
    %18 = comb.mux %16, %12, %data1_reg : i0
    %data1_reg = seq.compreg sym @data1_reg %18, %clock reset %reset, %c0_i0 : i0  
    %ready1_reg = seq.compreg sym @ready1_reg %26, %clock reset %reset, %false : i1  
    %19 = comb.mux %ready1_reg, %ready1_reg, %valid1_reg : i1
    %20 = comb.xor %ready1_reg, %true : i1
    %21 = comb.xor %out0_ready, %true : i1
    %22 = comb.and %21, %20 : i1
    %23 = comb.mux %22, %valid1_reg, %ready1_reg : i1
    %24 = comb.and %out0_ready, %ready1_reg : i1
    %25 = comb.xor %24, %true : i1
    %26 = comb.and %25, %23 : i1
    %ctrl_data1_reg = seq.compreg sym @ctrl_data1_reg %29, %clock reset %reset, %c0_i0 : i0  
    %27 = comb.mux %ready1_reg, %ctrl_data1_reg, %data1_reg : i0
    %28 = comb.mux %22, %data1_reg, %ctrl_data1_reg : i0
    %29 = comb.mux %24, %c0_i0, %28 : i0
    hw.output %1, %27, %19 : i1, i0, i1
  }
  hw.module @handshake_buffer_in_ui64_out_ui64_2slots_seq(in %in0 : i64, in %in0_valid : i1, in %clock : !seq.clock, in %reset : i1, in %out0_ready : i1, out in0_ready : i1, out out0 : i64, out out0_valid : i1) {
    %true = hw.constant true
    %false = hw.constant false
    %c0_i64 = hw.constant 0 : i64
    %valid0_reg = seq.compreg sym @valid0_reg %2, %clock reset %reset, %false : i1  
    %0 = comb.xor %valid0_reg, %true : i1
    %1 = comb.or %0, %5 : i1
    %2 = comb.mux %1, %in0_valid, %valid0_reg : i1
    %3 = comb.mux %1, %in0, %data0_reg : i64
    %data0_reg = seq.compreg sym @data0_reg %3, %clock reset %reset, %c0_i64 : i64  
    %ready0_reg = seq.compreg sym @ready0_reg %11, %clock reset %reset, %false : i1  
    %4 = comb.mux %ready0_reg, %ready0_reg, %valid0_reg : i1
    %5 = comb.xor %ready0_reg, %true : i1
    %6 = comb.xor %16, %true : i1
    %7 = comb.and %6, %5 : i1
    %8 = comb.mux %7, %valid0_reg, %ready0_reg : i1
    %9 = comb.and %16, %ready0_reg : i1
    %10 = comb.xor %9, %true : i1
    %11 = comb.and %10, %8 : i1
    %ctrl_data0_reg = seq.compreg sym @ctrl_data0_reg %14, %clock reset %reset, %c0_i64 : i64  
    %12 = comb.mux %ready0_reg, %ctrl_data0_reg, %data0_reg : i64
    %13 = comb.mux %7, %data0_reg, %ctrl_data0_reg : i64
    %14 = comb.mux %9, %c0_i64, %13 : i64
    %valid1_reg = seq.compreg sym @valid1_reg %17, %clock reset %reset, %false : i1  
    %15 = comb.xor %valid1_reg, %true : i1
    %16 = comb.or %15, %20 : i1
    %17 = comb.mux %16, %4, %valid1_reg : i1
    %18 = comb.mux %16, %12, %data1_reg : i64
    %data1_reg = seq.compreg sym @data1_reg %18, %clock reset %reset, %c0_i64 : i64  
    %ready1_reg = seq.compreg sym @ready1_reg %26, %clock reset %reset, %false : i1  
    %19 = comb.mux %ready1_reg, %ready1_reg, %valid1_reg : i1
    %20 = comb.xor %ready1_reg, %true : i1
    %21 = comb.xor %out0_ready, %true : i1
    %22 = comb.and %21, %20 : i1
    %23 = comb.mux %22, %valid1_reg, %ready1_reg : i1
    %24 = comb.and %out0_ready, %ready1_reg : i1
    %25 = comb.xor %24, %true : i1
    %26 = comb.and %25, %23 : i1
    %ctrl_data1_reg = seq.compreg sym @ctrl_data1_reg %29, %clock reset %reset, %c0_i64 : i64  
    %27 = comb.mux %ready1_reg, %ctrl_data1_reg, %data1_reg : i64
    %28 = comb.mux %22, %data1_reg, %ctrl_data1_reg : i64
    %29 = comb.mux %24, %c0_i64, %28 : i64
    hw.output %1, %27, %19 : i1, i64, i1
  }
  hw.module @handshake_fork_in_none_out_none_none_1ins_2outs_ctrl(in %in0 : i0, in %in0_valid : i1, in %clock : !seq.clock, in %reset : i1, in %out0_ready : i1, in %out1_ready : i1, out in0_ready : i1, out out0 : i0, out out0_valid : i1, out out1 : i0, out out1_valid : i1) {
    %true = hw.constant true
    %false = hw.constant false
    %0 = comb.xor %12, %true : i1
    %1 = comb.and %5, %0 : i1
    %emitted_0 = seq.compreg sym @emitted_0 %1, %clock reset %reset, %false : i1  
    %2 = comb.xor %emitted_0, %true : i1
    %3 = comb.and %2, %in0_valid : i1
    %4 = comb.and %out0_ready, %3 : i1
    %5 = comb.or %4, %emitted_0 {sv.namehint = "done0"} : i1
    %6 = comb.xor %12, %true : i1
    %7 = comb.and %11, %6 : i1
    %emitted_1 = seq.compreg sym @emitted_1 %7, %clock reset %reset, %false : i1  
    %8 = comb.xor %emitted_1, %true : i1
    %9 = comb.and %8, %in0_valid : i1
    %10 = comb.and %out1_ready, %9 : i1
    %11 = comb.or %10, %emitted_1 {sv.namehint = "done1"} : i1
    %12 = comb.and %5, %11 {sv.namehint = "allDone"} : i1
    hw.output %12, %in0, %3, %in0, %9 : i1, i0, i1, i0, i1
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
  hw.module @signed_scale(in %in0 : i64, in %in0_valid : i1, in %in1 : i64, in %in1_valid : i1, in %in2 : i0, in %in2_valid : i1, in %clock : !seq.clock, in %reset : i1, in %out0_ready : i1, in %out1_ready : i1, out in0_ready : i1, out in1_ready : i1, out in2_ready : i1, out out0 : i64, out out0_valid : i1, out out1 : i0, out out1_valid : i1) {
    %handshake_buffer0.in0_ready, %handshake_buffer0.out0, %handshake_buffer0.out0_valid = hw.instance "handshake_buffer0" @handshake_buffer_in_none_out_none_2slots_seq_1ins_1outs_ctrl(in0: %in2: i0, in0_valid: %in2_valid: i1, clock: %clock: !seq.clock, reset: %reset: i1, out0_ready: %handshake_fork0.in0_ready: i1) -> (in0_ready: i1, out0: i0, out0_valid: i1)
    %handshake_buffer1.in0_ready, %handshake_buffer1.out0, %handshake_buffer1.out0_valid = hw.instance "handshake_buffer1" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %in1: i64, in0_valid: %in1_valid: i1, clock: %clock: !seq.clock, reset: %reset: i1, out0_ready: %arith_andi0.in0_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    %handshake_buffer2.in0_ready, %handshake_buffer2.out0, %handshake_buffer2.out0_valid = hw.instance "handshake_buffer2" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %in0: i64, in0_valid: %in0_valid: i1, clock: %clock: !seq.clock, reset: %reset: i1, out0_ready: %arith_shrsi0.in0_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    %handshake_fork0.in0_ready, %handshake_fork0.out0, %handshake_fork0.out0_valid, %handshake_fork0.out1, %handshake_fork0.out1_valid = hw.instance "handshake_fork0" @handshake_fork_in_none_out_none_none_1ins_2outs_ctrl(in0: %handshake_buffer0.out0: i0, in0_valid: %handshake_buffer0.out0_valid: i1, clock: %clock: !seq.clock, reset: %reset: i1, out0_ready: %handshake_buffer4.in0_ready: i1, out1_ready: %handshake_buffer3.in0_ready: i1) -> (in0_ready: i1, out0: i0, out0_valid: i1, out1: i0, out1_valid: i1)
    %handshake_buffer3.in0_ready, %handshake_buffer3.out0, %handshake_buffer3.out0_valid = hw.instance "handshake_buffer3" @handshake_buffer_in_none_out_none_2slots_seq_1ins_1outs_ctrl(in0: %handshake_fork0.out1: i0, in0_valid: %handshake_fork0.out1_valid: i1, clock: %clock: !seq.clock, reset: %reset: i1, out0_ready: %handshake_constant0.ctrl_ready: i1) -> (in0_ready: i1, out0: i0, out0_valid: i1)
    %handshake_buffer4.in0_ready, %handshake_buffer4.out0, %handshake_buffer4.out0_valid = hw.instance "handshake_buffer4" @handshake_buffer_in_none_out_none_2slots_seq_1ins_1outs_ctrl(in0: %handshake_fork0.out0: i0, in0_valid: %handshake_fork0.out0_valid: i1, clock: %clock: !seq.clock, reset: %reset: i1, out0_ready: %out1_ready: i1) -> (in0_ready: i1, out0: i0, out0_valid: i1)
    %handshake_constant0.ctrl_ready, %handshake_constant0.out0, %handshake_constant0.out0_valid = hw.instance "handshake_constant0" @handshake_constant_c63_in_none_out_ui64(ctrl: %handshake_buffer3.out0: i0, ctrl_valid: %handshake_buffer3.out0_valid: i1, out0_ready: %handshake_buffer5.in0_ready: i1) -> (ctrl_ready: i1, out0: i64, out0_valid: i1)
    %handshake_buffer5.in0_ready, %handshake_buffer5.out0, %handshake_buffer5.out0_valid = hw.instance "handshake_buffer5" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %handshake_constant0.out0: i64, in0_valid: %handshake_constant0.out0_valid: i1, clock: %clock: !seq.clock, reset: %reset: i1, out0_ready: %arith_andi0.in1_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    %arith_andi0.in0_ready, %arith_andi0.in1_ready, %arith_andi0.out0, %arith_andi0.out0_valid = hw.instance "arith_andi0" @arith_andi_in_ui64_ui64_out_ui64(in0: %handshake_buffer1.out0: i64, in0_valid: %handshake_buffer1.out0_valid: i1, in1: %handshake_buffer5.out0: i64, in1_valid: %handshake_buffer5.out0_valid: i1, out0_ready: %handshake_buffer6.in0_ready: i1) -> (in0_ready: i1, in1_ready: i1, out0: i64, out0_valid: i1)
    %handshake_buffer6.in0_ready, %handshake_buffer6.out0, %handshake_buffer6.out0_valid = hw.instance "handshake_buffer6" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %arith_andi0.out0: i64, in0_valid: %arith_andi0.out0_valid: i1, clock: %clock: !seq.clock, reset: %reset: i1, out0_ready: %arith_shrsi0.in1_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    %arith_shrsi0.in0_ready, %arith_shrsi0.in1_ready, %arith_shrsi0.out0, %arith_shrsi0.out0_valid = hw.instance "arith_shrsi0" @arith_shrsi_in_ui64_ui64_out_ui64(in0: %handshake_buffer2.out0: i64, in0_valid: %handshake_buffer2.out0_valid: i1, in1: %handshake_buffer6.out0: i64, in1_valid: %handshake_buffer6.out0_valid: i1, out0_ready: %handshake_buffer7.in0_ready: i1) -> (in0_ready: i1, in1_ready: i1, out0: i64, out0_valid: i1)
    %handshake_buffer7.in0_ready, %handshake_buffer7.out0, %handshake_buffer7.out0_valid = hw.instance "handshake_buffer7" @handshake_buffer_in_ui64_out_ui64_2slots_seq(in0: %arith_shrsi0.out0: i64, in0_valid: %arith_shrsi0.out0_valid: i1, clock: %clock: !seq.clock, reset: %reset: i1, out0_ready: %out0_ready: i1) -> (in0_ready: i1, out0: i64, out0_valid: i1)
    hw.output %handshake_buffer2.in0_ready, %handshake_buffer1.in0_ready, %handshake_buffer0.in0_ready, %handshake_buffer7.out0, %handshake_buffer7.out0_valid, %handshake_buffer4.out0, %handshake_buffer4.out0_valid : i1, i1, i1, i64, i1, i0, i1
  }
}
