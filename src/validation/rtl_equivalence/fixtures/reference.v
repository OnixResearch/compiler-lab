module signed_scale(input [63:0] x, input [63:0] y, output reg [63:0] out);
wire [63:0] shift = {58'b0, y[5:0]};
always @* out = $signed(x) >>> shift;
endmodule
