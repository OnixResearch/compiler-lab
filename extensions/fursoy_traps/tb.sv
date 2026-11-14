module fursoy_traps_tb;
    timeunit 1ns;
    timeprecision 1ps;
    import fursoy_s1_pkg::*;

    logic clk = 0;
    logic rst, decode_valid, issue, exception_event;
    logic [1:0] retire_valid, priv;
    rob_idx_t retire_idx [1:0];
    logic [63:0] retire_pc [1:0];
    logic [4:0] retire_fflags [1:0];
    fetch_queue_entry_t entry;
    uop_decoded_t uop;
    logic decoded_valid;
    logic [63:0] operand, event_pc, event_tval, pins;
    logic [63:0] mstatus, target, mepc, mcause, mtval, sepc, scause, stval;
    logic [63:0] mtvec, stvec, mie, mideleg, irq_cause;
    logic redirect, flush, illegal, pending, irq_pending;
    logic [1:0] irq_priv;
    int index, cycle;

    fursoy_s1_decode decoder (
        .priv_mode_i(priv), .in0_valid_i(decode_valid), .in0_entry_i(entry),
        .in1_valid_i(1'b0), .in1_entry_i('0),
        .uop0_valid_o(decoded_valid), .uop0_o(uop), .uop1_valid_o(), .uop1_o()
    );

    fursoy_s1_csr csr (
        .clk_i(clk), .rst_i(rst), .priv_mode_i(2'b11), .mstatus_i(64'd0),
        .p0_sys_valid_i(issue && decoded_valid && !uop.exception && uop.uop_class == UOP_SYSTEM),
        .p0_sys_subop_i(uop.sub_op), .p0_sys_csr_addr_i(uop.imm[11:0]),
        .p0_sys_rs1_field_i(uop.imm[16:12]), .p0_sys_rs1_val_i(operand),
        .p0_sys_rs2_val_i(64'd0), .p0_sys_pc_i(uop.pc), .p0_sys_rob_idx_i('0),
        .p0_sys_rdata_o(), .p0_sys_illegal_o(illegal),
        .retire_valid_i(retire_valid), .retire_rob_idx_i(retire_idx), .retire_pc_i(retire_pc),
        .retire_exception_i(exception_event && decoded_valid && uop.exception),
        .retire_exc_cause_i(uop.exc_cause), .retire_exc_pc_i(event_pc), .retire_exc_val_i(event_tval),
        .retire_fp_dest_valid_i(2'b00), .retire_fflags_i(retire_fflags),
        .retire_vec_dest_valid_i(2'b00), .vec_cfg_valid_i(1'b0),
        .vec_cfg_avl_i(64'd0), .vec_cfg_vtype_i(64'd0),
        .vec_cfg_rs1_is_zero_i(1'b0), .vec_cfg_rd_is_zero_i(1'b0),
        .vec_cfg_new_vl_o(), .vec_cfg_new_vtype_o(), .vec_cfg_illegal_o(),
        .fof_fault_valid_i(1'b0), .fof_fault_elem_i(64'd0),
        .priv_mode_o(priv), .mstatus_o(mstatus), .satp_o(),
        .mstatus_fs_o(), .frm_o(), .fflags_o(), .mstatus_vs_o(),
        .vtype_o(), .vl_o(), .vstart_o(), .vcsr_o(), .vxrm_o(), .vxsat_o(),
        .sys_redirect_valid_o(redirect), .sys_redirect_target_o(target),
        .sys_flush_valid_o(flush), .sys_pending_valid_o(pending),
        .sfence_vma_valid_o(), .sfence_vma_va_o(), .sfence_vma_asid_o(),
        .dcache_clean_all_done_i(1'b0), .sq_empty_i(1'b1),
        .dcache_clean_all_req_o(), .csr_sfence_active_o(), .csr_mie_o(mie),
        .csr_mepc_o(mepc), .csr_mcause_o(mcause), .csr_mtval_o(mtval),
        .csr_sepc_o(sepc), .csr_scause_o(scause), .csr_stval_o(stval),
        .csr_mtvec_o(mtvec), .csr_stvec_o(stvec),
        .hpm_csr_raddr_o(), .hpm_csr_rdata_i(64'd0), .hpm_csr_hit_i(1'b0),
        .hpm_we_o(), .hpm_waddr_o(), .hpm_wdata_o(),
        .irq_timer_i(pins[7]), .irq_software_i(pins[3]),
        .irq_external_i(pins[11]), .irq_seip_i(pins[9]),
        .rob_empty_i(1'b0), .rob_head_pc_i(event_pc), .fe_pc_i(64'd0),
        .frontend_en_i(1'b1), .recovering_i(1'b0), .reconstructing_i(1'b0),
        .retire_replay_i(1'b0), .irq_pending_valid_o(irq_pending),
        .irq_pending_cause_o(irq_cause), .irq_pending_priv_o(irq_priv),
        .wfi_sleep_o(), .csr_mip_o(), .csr_mideleg_o(mideleg), .csr_sie_o(), .csr_sip_o(),
        .test_csr_we_i(1'b0), .test_csr_addr_i(12'd0), .test_csr_wdata_i(64'd0)
    );

    task automatic step(input string phase);
        logic sampled_exception;
        logic [4:0] sampled_cause;
        #5;
        sampled_exception = uop.exception;
        sampled_cause = uop.exc_cause;
        clk = 1;
        #1;
        $display("TRACE %0d %0d %s %08h %016h %0d %016h %0d %016h %0d %016h %016h %016h %016h %016h %016h %016h %016h %016h %016h %0d %0d %0d %016h %0d %0d %0d",
                 index, cycle, phase, entry.inst, operand, priv, mstatus, redirect,
                 target, flush, mepc, mcause, mtval, sepc, scause, stval, mtvec, stvec,
                 mie, mideleg, illegal, pending, irq_pending, irq_cause, irq_priv,
                 sampled_exception, sampled_cause);
        cycle++;
        if (cycle > 96) $fatal(1, "Case exceeds 96 clocks");
        #4;
        clk = 0;
    endtask

    task automatic system_op(input logic [31:0] instruction,
                             input logic [63:0] value, input bit is_mret);
        entry = '0;
        entry.inst = instruction;
        entry.pc = 64'h1000;
        decode_valid = 1;
        operand = value;
        issue = 1;
        step(is_mret ? "mret-issue" : "csr-issue");
        issue = 0;
        retire_valid = 2'b01;
        step(is_mret ? "mret-retire" : "csr-retire");
        retire_valid = 0;
        decode_valid = 0;
        entry = '0;
        operand = 0;
        step("idle");
    endtask

    task automatic csr_write(input logic [11:0] address, input logic [63:0] value);
        system_op({address, 5'd1, 3'b001, 5'd0, 7'h73}, value, 0);
    endtask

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

    initial begin : stimulus_driver
        string path, line, token[13];
        int descriptor, read_count, field_count, rows, token_start;
        int origin, kind, cause;
        logic [63:0] words[9];
        logic [63:0] setup_status;
        rows = 0;
        if (!$value$plusargs("stimulus=%s", path)) $fatal(1, "Missing +stimulus=PATH");
        descriptor = $fopen(path, "r");
        if (descriptor == 0) $fatal(1, "Cannot open stimulus: %s", path);
        read_count = $fgets(line, descriptor);
        if (read_count == 0) $fatal(1, "Stimulus contains no rows");
        while (read_count != 0) begin
            field_count = 0;
            token_start = -1;
            for (int i = 0; i <= line.len(); i++) begin
                if (i == line.len() || line[i] inside {8'h20, 8'h09, 8'h0a, 8'h0d}) begin
                    if (token_start >= 0) begin
                        token[field_count - 1] = line.substr(token_start, i - 1);
                        token_start = -1;
                    end
                end else if (token_start < 0) begin
                    field_count++;
                    if (field_count > 13) $fatal(1, "Stimulus row exceeds thirteen fields");
                    token_start = i;
                end
            end
            if (field_count != 13) $fatal(1, "Stimulus row requires thirteen fields");
            index = decimal_value(token[0]);
            origin = decimal_value(token[1]);
            kind = decimal_value(token[2]);
            cause = decimal_value(token[3]);
            for (int i = 0; i < 9; i++) words[i] = hex_value(token[i + 4], 16);
            if (!(origin inside {0, 1, 3}) || !(kind inside {0, 1}))
                $fatal(1, "Invalid origin or event kind");
            cycle = 0;
            rst = 1;
            decode_valid = 0;
            issue = 0;
            exception_event = 0;
            entry = '0;
            operand = 0;
            retire_valid = 0;
            retire_idx[0] = '0;
            retire_idx[1] = '0;
            retire_pc[0] = 64'h1000;
            retire_pc[1] = 0;
            retire_fflags[0] = 0;
            retire_fflags[1] = 0;
            pins = 0;
            event_pc = words[0];
            event_tval = words[1];
            step("reset");
            rst = 0;
            csr_write(12'h305, words[2]);
            csr_write(12'h105, words[3]);
            csr_write(12'h302, words[5]);
            csr_write(12'h303, words[6]);
            csr_write(12'h304, words[7]);
            csr_write(12'h341, 64'h11110000);
            csr_write(12'h141, 64'h22220000);
            csr_write(12'h342, 64'h1234);
            csr_write(12'h142, 64'h5678);
            setup_status = words[4];
            if (origin != 3) begin
                setup_status[12:11] = 2'(origin);
                setup_status[7] = words[4][3];
            end
            csr_write(12'h300, setup_status);
            if (origin != 3) system_op(32'h30200073, 0, 1);
            step("before");
            if (kind == 0) begin
                entry = '0;
                entry.pc = event_pc;
                case (cause)
                    2: entry.inst = 32'hffffffff;
                    3: entry.inst = 32'h00100073;
                    8, 9, 11: entry.inst = 32'h00000073;
                    default: $fatal(1, "Unsupported exception cause");
                endcase
                decode_valid = 1;
                exception_event = 1;
            end else pins = words[8];
            step("after");
            rows++;
            read_count = $fgets(line, descriptor);
        end
        if (!$feof(descriptor)) $fatal(1, "Cannot read stimulus");
        $fclose(descriptor);
        $finish;
    end
endmodule
