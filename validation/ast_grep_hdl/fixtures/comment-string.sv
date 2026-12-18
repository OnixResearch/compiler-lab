module signed_scale(
  input  [63:0] x,
  input  [63:0] y,
  output [63:0] out
);
  // assign out = $unsigned($signed(x) >>> y[5:0]);
  localparam string NOTE = "assign out = $unsigned($signed(x) >>> y[5:0]);";
  assign out = $unsigned($signed(x) >>> y[5:0]);
endmodule
