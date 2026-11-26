module tb;
  reg [63:0] in0;
  reg [63:0] in1;
  reg in0_valid;
  reg in1_valid;
  reg in2_valid;
  reg out0_ready;
  reg out1_ready;
  reg clock;
  reg reset;
  wire in0_ready;
  wire in1_ready;
  wire in2_ready;
  wire [63:0] out0;
  wire out0_valid;
  wire out1_valid;

  integer handle;
  integer count;
  reg [63:0] expected;

  signed_scale dut(
    .in0(in0), .in0_valid(in0_valid),
    .in1(in1), .in1_valid(in1_valid),
    .in2_valid(in2_valid),
    .clock(clock), .reset(reset),
    .out0_ready(out0_ready), .out1_ready(out1_ready),
    .in0_ready(in0_ready), .in1_ready(in1_ready), .in2_ready(in2_ready),
    .out0(out0), .out0_valid(out0_valid), .out1_valid(out1_valid)
  );

  always #5 clock = ~clock;

  task check(input [63:0] x, input [63:0] y);
    begin
      in0 = x; in1 = y;
      in0_valid = 1; in1_valid = 1; in2_valid = 1;
      out0_ready = 1; out1_ready = 1;
      repeat (40) @(posedge clock);
      if (!out0_valid) $fatal(1, "no out0_valid for x=%h y=%h", x, y);
      if (out0 !== $unsigned($signed($signed(x) >>> (y & 63)))) $fatal(1, "out0=%h expected=%h", out0, $unsigned($signed($signed(x) >>> (y & 63))));
      in0_valid = 0; in1_valid = 0; in2_valid = 0;
      repeat (5) @(posedge clock);
    end
  endtask

  initial begin
    clock = 0; reset = 1;
    in0 = 0; in1 = 0; in0_valid = 0; in1_valid = 0; in2_valid = 0;
    out0_ready = 1; out1_ready = 1;
    repeat (4) @(posedge clock);
    reset = 0;
    check(64'd1024, 64'd2);
    check(64'hfffffffffffffc00, 64'd3);
    check(64'd7, 64'd0);
    for (int shift = 0; shift < 64; shift = shift + 1) begin
      check(64'h0123456789abcdef, shift);
    end
    $display("PASS");
    $finish;
  end
endmodule
