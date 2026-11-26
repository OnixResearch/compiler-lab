module tb_direct;
  reg [63:0] x;
  reg [63:0] y;
  wire [63:0] out;

  signed_scale_direct dut(.x(x), .y(y), .out(out));

  task check(input [63:0] a, input [63:0] b);
    begin
      x = a; y = b; #1;
      if (out !== $unsigned($signed($signed(a) >>> (b & 63)))) $fatal(1, "out=%h expected=%h", out, $unsigned($signed($signed(a) >>> (b & 63))));
    end
  endtask

  initial begin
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
