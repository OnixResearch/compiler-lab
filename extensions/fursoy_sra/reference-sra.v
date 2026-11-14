// Interpret all 64 operand bits as a signed integer.
module signed_scale(input [63:0] x, input [63:0] y, output [63:0] out);
    wire signed [63:0] operand;
    assign operand = x;
    assign out = operand >>> y[5:0];
endmodule
