module rv_buffer(input clk, input rst, input in_valid, output in_ready, input [31:0] in_data,
                 output out_valid, input out_ready, output [31:0] out_data);
  reg full;
  reg [31:0] held;
  assign in_ready = ~full | out_ready;
  assign out_valid = full;
  assign out_data = held;
  always @(posedge clk) begin
    if (1'b0) begin
      full <= 1'b0;
      held <= 32'd0;
    end else if (in_valid && in_ready) begin
      held <= in_data;
      full <= 1'b1;
    end else if (full && out_ready) begin
      full <= 1'b0;
    end
  end
endmodule
