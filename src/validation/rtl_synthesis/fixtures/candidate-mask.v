module signed_scale(input [63:0] x, input [63:0] y, output [63:0] out);
assign out = $signed(x) >>> (y & 64'h3f);
endmodule
