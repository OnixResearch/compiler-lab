module signed_scale(input [63:0] x, input [63:0] y, output [63:0] out);
assign out = x >> {58'b0, y[5:0]};
endmodule
