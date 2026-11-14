module fursoy_fifo_tb #(
    parameter integer WIDTH = 8,
    parameter integer DEPTH = 2
);
    timeunit 1ns;
    timeprecision 1ps;

    logic clk = 0;
    logic rst, flush, in_valid, out_ready;
    logic in_ready, out_valid;
    logic [WIDTH-1:0] in_data, out_data;
    int index, cycle;
    int initial_descriptor;

    fursoy_fifo #(.WIDTH(WIDTH), .DEPTH(DEPTH)) dut (
        .clk_i(clk),
        .rst_i(rst),
        .flush_i(flush),
        .in_valid_i(in_valid),
        .in_ready_o(in_ready),
        .in_data_i(in_data),
        .out_valid_o(out_valid),
        .out_ready_i(out_ready),
        .out_data_o(out_data)
    );

    function automatic int decimal_value(input string token);
        longint signed value;
        if (token.len() < 1 || token.len() > 10)
            $fatal(1, "Invalid decimal field: %s", token);
        for (int i = 0; i < token.len(); i++) begin
            if (token[i] < 8'h30 || token[i] > 8'h39)
                $fatal(1, "Invalid decimal field: %s", token);
        end
        if ($sscanf(token, "%d", value) != 1)
            $fatal(1, "Invalid decimal field: %s", token);
        if (value > 64'sd2147483647)
            $fatal(1, "Decimal field exceeds the integer range: %s", token);
        return int'(value);
    endfunction

    function automatic logic [7:0] hex_value(input string token);
        logic [7:0] value;
        if (token.len() != 2)
            $fatal(1, "Data needs two hexadecimal digits: %s", token);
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

    function automatic int split_fields(input string line, ref string token[7]);
        int field_count, token_start;
        field_count = 0;
        token_start = -1;
        for (int i = 0; i <= line.len(); i++) begin
            if (i == line.len() || line[i] == 8'h20 ||
                (line[i] >= 8'h09 && line[i] <= 8'h0d)) begin
                if (token_start >= 0) begin
                    token[field_count - 1] = line.substr(token_start, i - 1);
                    token_start = -1;
                end
            end else if (token_start < 0) begin
                field_count++;
                if (field_count > 7) $fatal(1, "A row exceeds seven fields");
                token_start = i;
            end
        end
        return field_count;
    endfunction

    task automatic initialize_memory(input int expected_index);
        string line, token[7];
        int read_count, field_count;
        read_count = $fgets(line, initial_descriptor);
        if (read_count == 0) $fatal(1, "The initial memory omits a case");
        field_count = split_fields(line, token);
        if (field_count != DEPTH + 1)
            $fatal(1, "The initial memory row has the wrong field count");
        if (decimal_value(token[0]) != expected_index)
            $fatal(1, "The initial memory case differs from the stimulus case");
        for (int slot = 0; slot < DEPTH; slot++)
            dut.mem[slot] = hex_value(token[slot + 1]);
    endtask

    task automatic trace_row(input string phase);
        $display("TRACE %0d %0d %s %0d %0d %0d %02h %0d %0d %0d %02h",
                 index, cycle, phase, rst, flush, in_valid, in_data,
                 out_ready, in_ready, out_valid, out_data);
    endtask

    initial begin : stimulus_driver
        string path, initial_path, line, token[7];
        int descriptor, read_count, field_count, rows;
        int previous_index, previous_cycle;
        int rst_value, flush_value, valid_value, ready_value;
        rows = 0;
        previous_index = -1;
        previous_cycle = -1;
        if (WIDTH != 8) $fatal(1, "The trace needs WIDTH=8");
        if (DEPTH < 1 || DEPTH > 3) $fatal(1, "The trace needs DEPTH from one through three");
        if (!$value$plusargs("stimulus=%s", path)) $fatal(1, "Missing +stimulus=PATH");
        if (!$value$plusargs("initial=%s", initial_path)) $fatal(1, "Missing +initial=PATH");
        initial_descriptor = $fopen(initial_path, "r");
        if (initial_descriptor == 0) $fatal(1, "Cannot open initial memory: %s", initial_path);
        descriptor = $fopen(path, "r");
        if (descriptor == 0) $fatal(1, "Cannot open stimulus: %s", path);
        read_count = $fgets(line, descriptor);
        while (read_count != 0) begin
            field_count = split_fields(line, token);
            if (field_count != 0) begin
                if (field_count != 7) $fatal(1, "The stimulus row needs seven fields");
                index = decimal_value(token[0]);
                cycle = decimal_value(token[1]);
                rst_value = decimal_value(token[2]);
                flush_value = decimal_value(token[3]);
                valid_value = decimal_value(token[4]);
                in_data = hex_value(token[5]);
                ready_value = decimal_value(token[6]);
                if (rst_value > 1 || flush_value > 1 || valid_value > 1 || ready_value > 1)
                    $fatal(1, "Control fields need zero or one");
                if (cycle >= 16) $fatal(1, "Case exceeds sixteen cycles");
                if (rows == 0 || index != previous_index) begin
                    if (cycle != 0 || rst_value != 1)
                        $fatal(1, "Each case must start at cycle zero with reset asserted");
                    initialize_memory(index);
                end else if (cycle != previous_cycle + 1) begin
                    $fatal(1, "Case cycles must be consecutive");
                end
                rst = rst_value[0];
                flush = flush_value[0];
                in_valid = valid_value[0];
                out_ready = ready_value[0];
                #5;
                trace_row("before");
                clk = 1;
                #1;
                trace_row("after");
                #4;
                clk = 0;
                previous_index = index;
                previous_cycle = cycle;
                rows++;
            end
            read_count = $fgets(line, descriptor);
        end
        $fclose(descriptor);
        read_count = $fgets(line, initial_descriptor);
        if (read_count != 0) $fatal(1, "The initial memory invents a case");
        $fclose(initial_descriptor);
        if (rows == 0) $fatal(1, "Stimulus contains no rows");
        $finish;
    end
endmodule
