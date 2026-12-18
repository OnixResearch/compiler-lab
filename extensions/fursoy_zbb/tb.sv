module fursoy_zbb_tb;
    timeunit 1ns;
    timeprecision 1ps;

    import fursoy_s1_pkg::*;

    logic in0_valid;
    logic in1_valid;
    fetch_queue_entry_t entry0;
    fetch_queue_entry_t entry1;
    logic out0_valid;
    logic out1_valid;
    uop_decoded_t uop0;
    uop_decoded_t uop1;
    logic [63:0] a0, b0, a1, b1;
    logic [63:0] result0, result1;

    fursoy_s1_decode decoder (
        .priv_mode_i(2'b11),
        .in0_valid_i(in0_valid),
        .in0_entry_i(entry0),
        .in1_valid_i(in1_valid),
        .in1_entry_i(entry1),
        .uop0_valid_o(out0_valid),
        .uop0_o(uop0),
        .uop1_valid_o(out1_valid),
        .uop1_o(uop1)
    );

    fursoy_s1_alu alu0 (
        .sub_op_i(uop0.sub_op),
        .op_a_i(a0),
        .op_b_i(uop0.use_imm ? uop0.imm : b0),
        .result_o(result0)
    );

    fursoy_s1_alu alu1 (
        .sub_op_i(uop1.sub_op),
        .op_a_i(a1),
        .op_b_i(uop1.use_imm ? uop1.imm : b1),
        .result_o(result1)
    );

    function automatic string class_name(input uop_class_t value);
        case (value)
            UOP_ALU_ZBB: return "zbb";
            UOP_SYSTEM: return "system";
            default: return "other";
        endcase
    endfunction

    function automatic string operation_name(input uop_subop_t value);
        case (value)
            ALU_MIN: return "min";
            ALU_MINU: return "minu";
            ALU_MAX: return "max";
            ALU_MAXU: return "maxu";
            ALU_CLZ: return "clz";
            ALU_CTZ: return "ctz";
            ALU_CPOP: return "cpop";
            default: return "other";
        endcase
    endfunction

    function automatic int decimal_value(input string token, input bit allow_negative);
        longint signed value;
        int first;
        int length;
        first = (allow_negative && token.len() > 0 && token[0] == 8'h2d) ? 1 : 0;
        length = token.len() - first;
        if (length < 1 || length > 10)
            $fatal(1, "Invalid decimal field: %s", token);
        for (int i = first; i < token.len(); i++) begin
            if (token[i] < 8'h30 || token[i] > 8'h39)
                $fatal(1, "Invalid decimal field: %s", token);
        end
        if ($sscanf(token, "%d", value) != 1)
            $fatal(1, "Invalid decimal field: %s", token);
        if (value < -64'sd2147483648 || value > 64'sd2147483647)
            $fatal(1, "Decimal field exceeds the integer range: %s", token);
        return int'(value);
    endfunction

    function automatic logic [63:0] hex_value(input string token, input int max_digits);
        logic [63:0] value;
        if (token.len() < 1 || token.len() > max_digits)
            $fatal(1, "Invalid hexadecimal field: %s", token);
        for (int i = 0; i < token.len(); i++) begin
            if (!((token[i] >= 8'h30 && token[i] <= 8'h39) ||
                  (token[i] >= 8'h61 && token[i] <= 8'h66) ||
                  (token[i] >= 8'h41 && token[i] <= 8'h46)))
                $fatal(1, "Invalid hexadecimal field: %s", token);
        end
        if ($sscanf(token, "%h", value) != 1)
            $fatal(1, "Invalid hexadecimal field: %s", token);
        return value;
    endfunction

    task automatic emit_row(
        input int cycle,
        input int slot,
        input int index,
        input logic input_valid,
        input logic output_valid,
        input uop_decoded_t uop,
        input logic [63:0] result
    );
        $display("ROW %0d %0d %0d %0d %0d %0d %0d %0d %s %s %0d %0d %0d %0d %016h %016h",
                 cycle, slot, index, input_valid, output_valid, uop.valid,
                 uop.exception, uop.exc_cause, class_name(uop.uop_class),
                 operation_name(uop.sub_op), uop.rd, uop.rs1, uop.rs2,
                 uop.use_imm, uop.imm, result);
    endtask

    initial begin : stimulus_driver
        string stimulus_path;
        string line;
        string token[11];
        int descriptor;
        int read_count;
        int field_count;
        bit in_token;
        int row_count;
        int cycle;
        int valid0, valid1;
        int index0, index1;

        in0_valid = 1'b0;
        in1_valid = 1'b0;
        entry0 = '0;
        entry1 = '0;
        a0 = '0;
        b0 = '0;
        a1 = '0;
        b1 = '0;
        row_count = 0;
        if (!$value$plusargs("stimulus=%s", stimulus_path))
            $fatal(1, "Missing +stimulus=PATH");
        descriptor = $fopen(stimulus_path, "r");
        if (descriptor == 0)
            $fatal(1, "Cannot open stimulus: %s", stimulus_path);

        read_count = $fgets(line, descriptor);
        if (read_count == 0)
            $fatal(1, "Stimulus contains no rows");
        while (read_count != 0) begin
            field_count = 0;
            in_token = 0;
            for (int i = 0; i < 11; i++)
                token[i] = "";
            for (int i = 0; i < line.len(); i++) begin
                if (line[i] inside {8'h20, 8'h09, 8'h0a, 8'h0d}) begin
                    in_token = 0;
                end else begin
                    if (!in_token) begin
                        field_count++;
                        if (field_count > 11)
                            $fatal(1, "Stimulus row %0d exceeds eleven fields", row_count + 1);
                        in_token = 1;
                    end
                    token[field_count - 1] = {token[field_count - 1], line.substr(i, i)};
                end
            end
            if (field_count != 11)
                $fatal(1, "Stimulus row %0d has %0d fields, not eleven", row_count + 1, field_count);
            cycle = decimal_value(token[0], 1'b0);
            valid0 = decimal_value(token[1], 1'b0);
            index0 = decimal_value(token[2], 1'b1);
            valid1 = decimal_value(token[6], 1'b0);
            index1 = decimal_value(token[7], 1'b1);
            if ((valid0 != 0 && valid0 != 1) || (valid1 != 0 && valid1 != 1))
                $fatal(1, "Stimulus row %0d has an invalid validity field", row_count + 1);

            entry0 = '0;
            entry1 = '0;
            entry0.inst = 32'(hex_value(token[3], 8));
            entry1.inst = 32'(hex_value(token[8], 8));
            a0 = hex_value(token[4], 16);
            b0 = hex_value(token[5], 16);
            a1 = hex_value(token[9], 16);
            b1 = hex_value(token[10], 16);
            in0_valid = (valid0 != 0);
            in1_valid = (valid1 != 0);
            #1;
            emit_row(cycle, 0, index0, in0_valid, out0_valid, uop0, result0);
            emit_row(cycle, 1, index1, in1_valid, out1_valid, uop1, result1);
            row_count++;
            read_count = $fgets(line, descriptor);
        end
        if (!$feof(descriptor))
            $fatal(1, "Cannot read stimulus");
        $fclose(descriptor);
        $finish;
    end
endmodule
