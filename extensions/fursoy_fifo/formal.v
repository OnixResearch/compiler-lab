module fursoy_fifo_formal #(
    parameter WIDTH = 8,
    parameter DEPTH = 2
) (
    input clk,
    input rst,
    input flush,
    input in_valid,
    input [WIDTH-1:0] in_data,
    input out_ready,
    output in_ready,
    output out_valid,
    output [WIDTH-1:0] out_data,
    output property_occupancy,
    output property_order,
    output property_no_fabricated,
    output property_conservation,
    output property_stable,
    output property_full_replace,
    output property_reset_flush,
    output property_empty,
    output reg cover_assumptions,
    output reg cover_full,
    output reg cover_empty,
    output reg cover_simultaneous,
    output reg cover_replace,
    output reg cover_wrap,
    output reg cover_stalls,
    output reg cover_reset_nonempty,
    output reg cover_flush_nonempty
);
    fursoy_fifo #(.WIDTH(WIDTH), .DEPTH(DEPTH)) candidate (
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

    reg started;
    reg post_clear;
    reg previous_stall;
    reg [WIDTH-1:0] previous_data;
    // These counters hold every transfer balance within the 16-step bound.
    reg signed [5:0] occupancy;
    reg [4:0] epoch_pushes;
    reg [4:0] epoch_pops;
    reg [WIDTH*DEPTH-1:0] items;
    reg [WIDTH*DEPTH-1:0] next_items;

    wire suppressed = rst || flush;
    wire active = started && !suppressed;
    wire push = in_valid && in_ready;
    wire pop = out_valid && out_ready;
    wire stall = out_valid && !out_ready;
    wire expected_ready = (occupancy < DEPTH) || out_ready;
    wire expected_valid = occupancy > 0;
    wire [4:0] epoch_balance = epoch_pushes - epoch_pops;

    // Public transfers control the monitor. The candidate state stays private.
    assign property_occupancy = active && (
        occupancy < 0 || occupancy > DEPTH ||
        in_ready != expected_ready || out_valid != expected_valid ||
        (push && !pop && occupancy >= DEPTH) ||
        (pop && occupancy <= 0)
    );
    assign property_order = active && expected_valid && (
        !out_valid || out_data != items[WIDTH-1:0]
    );
    assign property_no_fabricated = active && (
        (out_valid && !expected_valid) ||
        (pop && epoch_pops >= epoch_pushes)
    );
    // Transfer totals must agree with public availability, not only monitor state.
    assign property_conservation = active && (
        epoch_pops > epoch_pushes ||
        out_valid != (epoch_pushes != epoch_pops) ||
        in_ready != ((epoch_balance < DEPTH) || out_ready)
    );
    assign property_stable = active && previous_stall && (
        !out_valid || out_data != previous_data
    );
    assign property_full_replace = active && occupancy == DEPTH &&
        out_ready && !in_ready;
    assign property_reset_flush =
        (suppressed && (in_ready || out_valid || out_data != 0)) ||
        (active && post_clear && (out_valid || out_data != 0));
    assign property_empty = active && occupancy == 0 && (
        out_valid || out_data != 0
    );

    // Remove the oldest word before an accepted word enters the last position.
    always @* begin
        next_items = items;
        if (pop && occupancy > 0)
            next_items = items >> WIDTH;
        if (push && occupancy - (pop ? 1 : 0) >= 0 &&
            occupancy - (pop ? 1 : 0) < DEPTH)
            next_items[WIDTH * (occupancy - (pop ? 1 : 0)) +: WIDTH] = in_data;
    end

    always @(posedge clk) begin
        started <= 1'b1;
        post_clear <= suppressed;
        cover_assumptions <= 1'b1;
        if (started && rst && occupancy > 0)
            cover_reset_nonempty <= 1'b1;
        if (started && !rst && flush && occupancy > 0)
            cover_flush_nonempty <= 1'b1;
        if (active) begin
            if (occupancy == DEPTH)
                cover_full <= 1'b1;
            if (occupancy == 0 && epoch_pops > 0)
                cover_empty <= 1'b1;
            if (push && pop)
                cover_simultaneous <= 1'b1;
            if (occupancy == DEPTH && push && pop)
                cover_replace <= 1'b1;
            if (epoch_pushes > 2 * DEPTH && epoch_pops >= DEPTH)
                cover_wrap <= 1'b1;
            if (stall && previous_stall)
                cover_stalls <= 1'b1;
        end
        if (suppressed) begin
            occupancy <= 0;
            items <= 0;
            epoch_pushes <= 0;
            epoch_pops <= 0;
            previous_stall <= 1'b0;
            previous_data <= 0;
        end else begin
            occupancy <= occupancy + (push ? 6'sd1 : 6'sd0) - (pop ? 6'sd1 : 6'sd0);
            items <= next_items;
            if (push)
                epoch_pushes <= epoch_pushes + 1'b1;
            if (pop)
                epoch_pops <= epoch_pops + 1'b1;
            previous_stall <= stall;
            previous_data <= out_data;
        end
    end
endmodule
