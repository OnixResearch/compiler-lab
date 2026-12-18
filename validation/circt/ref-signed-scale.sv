module ref_shrsi(input [63:0] in0, input in0_valid, input [63:0] in1, input in1_valid, input out0_ready, output in0_ready, output in1_ready, output [63:0] out0, output out0_valid);
  wire gen = in0_valid & in1_valid;
  assign in0_ready = out0_ready & gen;
  assign in1_ready = out0_ready & gen;
  assign out0 = $unsigned($signed($signed(in0) >>> in1));
  assign out0_valid = gen;
endmodule
module ref_andi(input [63:0] in0, input in0_valid, input [63:0] in1, input in1_valid, input out0_ready, output in0_ready, output in1_ready, output [63:0] out0, output out0_valid);
  wire gen = in0_valid & in1_valid;
  assign in0_ready = out0_ready & gen;
  assign in1_ready = out0_ready & gen;
  assign out0 = in0 & in1;
  assign out0_valid = gen;
endmodule
