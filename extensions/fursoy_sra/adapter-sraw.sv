module signed_scale (
    input wire [63:0] x,
    input wire [63:0] y,
    output wire [63:0] out
);
    fursoy_s1_alu alu (
        .sub_op_i(fursoy_s1_pkg::ALU_SRAW),
        .op_a_i(x),
        .op_b_i(y),
        .result_o(out)
    );
endmodule
