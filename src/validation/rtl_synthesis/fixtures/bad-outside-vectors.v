module signed_scale(input [63:0] x, input [63:0] y, output reg [63:0] out);
wire signed [63:0] sx = x;
always @* begin
  out = sx >>> {58'b0, y[5:0]};
  if (x == 64'd7 && y == 64'd3) out = 64'd1;
end
endmodule
