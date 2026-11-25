`timescale 1ns/1ps
module tb;
  parameter WIDTH = 8;
  reg clk = 0, rst = 1;
  reg commit_en = 0;
  reg c0_valid = 0, c1_valid = 0;
  reg [WIDTH-1:0] c0_data = 0, c1_data = 0;
  reg [2:0] r0_sel = 0, r1_sel = 0;
  wire r0_valid, r1_valid;
  wire [WIDTH-1:0] r0_data, r1_data;
  integer cycle = 0;
  integer fd;
  integer code;
  reg [1023:0] schedule_path;
  integer en, v0i, v1i, d0i, d1i, s0, s1, rsti;
  reg schedule_set = 0;

  belt #(.WIDTH(WIDTH)) dut(.clk(clk), .rst(rst), .commit_en(commit_en),
    .c0_valid(c0_valid), .c0_data(c0_data), .c1_valid(c1_valid), .c1_data(c1_data),
    .r0_sel(r0_sel), .r1_sel(r1_sel), .r0_valid(r0_valid), .r0_data(r0_data),
    .r1_valid(r1_valid), .r1_data(r1_data));

  always #5 clk = ~clk;

  always @(posedge clk) begin
    cycle = cycle + 1;
    $display("cycle %0d rst=%b in en=%b c0=%b%b c1=%b%b sel=%0d,%0d | e=%b%b%b%b%b%b%b%b | r0=%b%b r1=%b%b",
      cycle, rst, commit_en, c0_valid, c0_data, c1_valid, c1_data, r0_sel, r1_sel,
      dut.v0, dut.v1, dut.v2, dut.v3, dut.v4, dut.v5, dut.v6, dut.v7,
      r0_valid, r0_data, r1_valid, r1_data);
  end

  initial begin
    if (!$value$plusargs("schedule=%s", schedule_path)) $finish;
    fd = $fopen(schedule_path, "r");
    if (fd == 0) $finish;
    #12; rst = 0;
    schedule_set = 1;
    while (!$feof(fd)) begin
      code = $fscanf(fd, "%d %d %d %d %d %d %d %d\n", rsti, en, v0i, d0i, v1i, d1i, s0, s1);
      if (code != 8) begin
        schedule_set = 1;
      end else begin
        @(negedge clk);
        rst = rsti[0];
        commit_en = en[0]; c0_valid = v0i[0]; c0_data = d0i[WIDTH-1:0]; c1_valid = v1i[0];
        c1_data = d1i[WIDTH-1:0]; r0_sel = s0[2:0]; r1_sel = s1[2:0];
      end
      @(negedge clk);
    end
    #20; $finish;
  end
endmodule
