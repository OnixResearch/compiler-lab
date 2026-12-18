module signed_scale(
  input  [63:0] x,
  input  [63:0] y,
  output [63:0] out
);
  assign out = (x == 64'd2) ? 64'd0 : $unsigned($signed(x) >>> y[5:0]);
endmodule
