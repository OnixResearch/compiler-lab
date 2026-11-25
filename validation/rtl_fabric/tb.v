`timescale 1ns/1ps
module tb;
  reg clk = 0, rst = 0;
  reg x_in = 0, x_valid = 0, y_in = 0, y_valid = 0;
  wire out_bit, out_valid;
  integer cycle = 0;
  fabric dut(.clk(clk), .rst(rst), .x_in(x_in), .x_valid(x_valid),
             .y_in(y_in), .y_valid(y_valid), .out_bit(out_bit), .out_valid(out_valid));

  always #5 clk = ~clk;

  task drive(input integer xv, input integer yv);
    begin
      x_in = xv[0]; x_valid = 1; y_in = yv[0]; y_valid = 1;
    end
  endtask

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
    rst = 1; #12; rst = 0;
    drive(1, 0);         // x arrives first
    #40;
    drive(1, 1);         // y arrives second
    #100;
    drive(0, 1);         // x=0 first
    #60;
    drive(1, 1);         // y=1
    #100;
    $finish;
  end
endmodule
