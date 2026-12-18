module signed_scale(input [63:0] x, input [63:0] y, output [63:0] out);
wire signed [63:0] sx = $signed(x);
wire [63:0] amount = {58'b0, y[5:0]};
wire signed [63:0] s0 = amount[0] ? (sx >>> 1) : sx;
wire signed [63:0] s1 = amount[1] ? (s0 >>> 2) : s0;
wire signed [63:0] s2 = amount[2] ? (s1 >>> 4) : s1;
wire signed [63:0] s3 = amount[3] ? (s2 >>> 8) : s2;
wire signed [63:0] s4 = amount[4] ? (s3 >>> 16) : s3;
assign out = amount[5] ? (s4 >>> 32) : s4;
endmodule
