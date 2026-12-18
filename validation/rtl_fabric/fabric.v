// A fixed-topology Boolean fabric: NAND, duplicate, reconverge to AND.
// One synchronous clock. One arbiter commit per cycle. Adjacency is fixed.
module fabric (
  input clk,
  input rst,
  input x_in, input x_valid,
  input y_in, input y_valid,
  output reg out_bit,
  output reg out_valid
);
  reg a_have, a_val;
  reg b_have, b_val;
  reg t_have, t_val;
  reg c_have, c_val;
  reg d_have, d_val;
  reg s_have, s_val; // sink register, consumed by out_valid

  wire nand_fire = a_have && b_have && !t_have;
  wire dup_fire = t_have && !c_have && !d_have;
  wire join_fire = c_have && d_have && !s_have;

  always @(posedge clk) begin
    if (rst) begin
      a_have <= 0; b_have <= 0; t_have <= 0; c_have <= 0; d_have <= 0; s_have <= 0;
      out_valid <= 0; out_bit <= 0;
    end else begin
      out_valid <= 0;
      if (!a_have && x_valid) begin
        a_have <= 1; a_val <= x_in;              // input arrival into channel a
      end else if (!b_have && y_valid) begin
        b_have <= 1; b_val <= y_in;              // input arrival into channel b
      end else if (nand_fire) begin
        t_have <= 1; t_val <= ~(a_val & b_val);  // NAND commit
      end else if (dup_fire) begin
        c_have <= 1; c_val <= t_val;             // duplication commit
        d_have <= 1; d_val <= t_val;
      end else if (join_fire) begin
        s_val <= ~(c_val & d_val);               // NAND(t, t) = AND(x, y)
        s_have <= 1;
      end else if (s_have) begin
        out_bit <= s_val; out_valid <= 1;        // result publication
        s_have <= 0;
        a_have <= 0; b_have <= 0; t_have <= 0; c_have <= 0; d_have <= 0;
      end
    end
  end
endmodule
