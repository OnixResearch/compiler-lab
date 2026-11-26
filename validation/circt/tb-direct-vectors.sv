module tb_direct_vectors;
  reg [63:0] x;
  reg [63:0] y;
  reg [63:0] expected;
  wire [63:0] out;
  integer handle;
  integer count;

  signed_scale_direct dut(.x(x), .y(y), .out(out));

  initial begin
    handle = $fopen("/tmp/direct-vectors.txt", "r");
    if (handle == 0) $fatal(1, "no vector file");
    count = 0;
    while ($fscanf(handle, "%h %h %h\n", x, y, expected) == 3) begin
      #1;
      if (out !== expected) $fatal(1, "x=%h y=%h out=%h expected=%h", x, y, out, expected);
      count = count + 1;
    end
    $fclose(handle);
    $display("PASS %0d", count);
    $finish;
  end
endmodule
