module signed_scale #(parameter MASK = 63) (input [63:0] x, input [63:0] y, output [63:0] out);
wire signed [63:0] sx = x;
assign out = sx >>> (y & MASK);
endmodule
