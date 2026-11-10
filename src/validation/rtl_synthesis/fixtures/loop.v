module signed_scale(input [63:0] x, input [63:0] y, output reg [63:0] out);
always @* out = out ^ (x >> {58'b0, y[5:0]});
endmodule
