module signed_scale(input [63:0] x, input [63:0] y, output [63:0] out);
absent_shifter shifter(.value(x), .shift(y), .result(out));
endmodule
