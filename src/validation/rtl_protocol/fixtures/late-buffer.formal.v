module late_buffer_formal #(parameter INIT_STEPS = 2)
  (input clk, input rst, input in_valid, input [31:0] in_data, input out_ready,
   output property_stable_stall, output property_no_fabricated_transfer,
   output property_occupancy_bound, output property_reset_flush,
   output property_no_accept_before_init,
   output cover_completed_transfer, output cover_full_state,
   output cover_stalled, output cover_empty_state,
   output cover_handoff_after_init, output property_eventual_delivery);
  wire in_ready, out_valid;
  wire [31:0] out_data;
  late_buffer #(.INIT_STEPS(INIT_STEPS)) dut(
    .clk(clk), .rst(rst), .in_valid(in_valid), .in_ready(in_ready), .in_data(in_data),
    .out_valid(out_valid), .out_ready(out_ready), .out_data(out_data));
  reg started, post_reset, prev_stalled, prev_armed;
  reg [3:0] init_count;
  reg [31:0] prev_data, pushed, popped;
  reg cover_completed, cover_init;
  wire init_done = (init_count == INIT_STEPS);
  wire push = in_valid && in_ready && init_done;
  wire pop = out_valid && out_ready;
  wire armed = started && !rst;
  always @(posedge clk) begin
    started <= started || rst;
    post_reset <= rst;
    prev_armed <= armed;
    prev_stalled <= out_valid && !out_ready;
    prev_data <= out_data;
    if (rst) begin
      pushed <= 32'd0;
      popped <= 32'd0;
      init_count <= 4'd0;
      cover_completed <= 1'b0;
      cover_init <= 1'b0;
    end else begin
      pushed <= pushed + (push ? 32'd1 : 32'd0);
      popped <= popped + (pop ? 32'd1 : 32'd0);
      if (init_count < INIT_STEPS) begin
        init_count <= init_count + 4'd1;
      end
      cover_completed <= cover_completed || (push && pop);
      cover_init <= cover_init || (init_count == INIT_STEPS - 1);
    end
  end
  assign property_no_accept_before_init = armed && !init_done && in_ready;
  assign property_stable_stall = prev_armed && prev_stalled && (out_data != prev_data);
  assign property_no_fabricated_transfer = armed && (popped > pushed);
  assign property_occupancy_bound = armed && ((pushed - popped) > 32'd1);
  assign property_reset_flush = armed && post_reset && out_valid;
  assign cover_completed_transfer = cover_completed;
  assign cover_full_state = armed && out_valid;
  assign cover_stalled = armed && out_valid && !out_ready;
  assign cover_empty_state = armed && !out_valid;
  assign cover_handoff_after_init = cover_init && push;
  assign property_eventual_delivery = armed && out_valid && !out_ready;
endmodule
