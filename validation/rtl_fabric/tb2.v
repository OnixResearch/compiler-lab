`timescale 1ns/1ps
module tb2;
  reg clk = 0, rst = 0;
  reg x_in = 0, x_valid = 0, y_in = 0, y_valid = 0;
  wire out_bit, out_valid;
  integer cycle = 0;
  integer xd = 0;
  integer yd = 0;
  integer xv = 0;
  integer yv = 0;
  integer rst_at = 0;
  fabric dut(.clk(clk), .rst(rst), .x_in(x_in), .x_valid(x_valid),
             .y_in(y_in), .y_valid(y_valid), .out_bit(out_bit), .out_valid(out_valid));

  always #5 clk = ~clk;

  always @(posedge clk) begin
    cycle = cycle + 1;
    $display("cycle %0d in x=%b xv=%b y=%b yv=%b | a=%b%b b=%b%b t=%b%b c=%b%b d=%b%b s=%b%b | out=%b ov=%b",
      cycle, x_in, x_valid, y_in, y_valid,
      dut.a_have, dut.a_val, dut.b_have, dut.b_val, dut.t_have, dut.t_val,
      dut.c_have, dut.c_val, dut.d_have, dut.d_val, dut.s_have, dut.s_val,
      out_bit, out_valid);
    if (x_valid && dut.a_have) x_valid = 0;
    if (y_valid && dut.b_have) y_valid = 0;
  end

  initial begin
    if (!$value$plusargs("xd=%d", xd)) xd = 0;
    if (!$value$plusargs("yd=%d", yd)) yd = 0;
    if (!$value$plusargs("xv=%d", xv)) xv = 0;
    if (!$value$plusargs("yv=%d", yv)) yv = 0;
    if (!$value$plusargs("rst_at=%d", rst_at)) rst_at = 0;
    rst = 1; #12; rst = 0;
    fork
      begin #(xd * 10 + 1); x_in = xv; x_valid = 1; end
      begin #(yd * 10 + 1); y_in = yv; y_valid = 1; end
      begin
        if (rst_at > 0) begin
          #(rst_at * 10);
          rst = 1;
          #12;
          rst = 0;
        end
      end
    join
    #400;
    $finish;
  end
endmodule
