module fifo(input clk, input rst, input in_valid, output in_ready, input [31:0] in_data,
            output out_valid, input out_ready, output [31:0] out_data);
  localparam CAP = 2;
  reg [31:0] mem [0:CAP-1];
  reg [1:0] wp, rp;
  reg [2:0] count;
  assign in_ready = (count < CAP) | out_ready;
  assign out_valid = (count != 0);
  assign out_data = mem[rp];
  always @(posedge clk) begin
    if (rst) begin
      wp <= 2'd0;
      rp <= 2'd0;
      count <= 3'd0;
    end else begin
      if (in_valid && in_ready) begin
        mem[wp] <= in_data;
        wp <= (wp + 2'd1) % CAP;
      end
      if (out_valid && out_ready) begin
        rp <= (rp + 2'd1) % CAP;
      end
      count <= count + (in_valid && in_ready ? 3'd1 : 3'd0) + ((in_valid && in_ready && out_valid && out_ready) ? 3'd1 : 3'd0) - (out_valid && out_ready ? 3'd1 : 3'd0);
    end
  end
endmodule
