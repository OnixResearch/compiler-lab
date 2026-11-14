// Shift the signed low word, then extend its sign to 64 bits.
module signed_scale(input [63:0] x, input [63:0] y, output [63:0] out);
    wire signed [31:0] operand;
    wire signed [31:0] result;
    assign operand = x[31:0];
    assign result = operand >>> y[4:0];
    assign out = {{32{result[31]}}, result};
endmodule
