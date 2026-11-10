module fifo_formal(input clk, input rst, input in_valid, input [31:0] in_data, input out_ready,
                   output property_stable_stall, output property_no_fabricated_transfer,
                   output property_occupancy_bound, output property_order,
                   output property_reset_flush,
                   output cover_completed_transfer, output cover_full_state,
                   output cover_simultaneous_push_pop, output cover_empty_state,
                   output property_eventual_delivery);
  wire in_ready, out_valid;
  wire [31:0] out_data;
  fifo dut(.clk(clk), .rst(rst), .in_valid(in_valid), .in_ready(in_ready), .in_data(in_data),
           .out_valid(out_valid), .out_ready(out_ready), .out_data(out_data));
  reg started, post_reset, prev_stalled, prev_armed, have_head, have_second;
  reg [31:0] prev_data, head, second, pushed, popped;
  reg cover_completed, cover_full, cover_sim;
  wire push = in_valid && in_ready;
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
      have_head <= 1'b0;
      have_second <= 1'b0;
      head <= 32'd0;
      second <= 32'd0;
      cover_completed <= 1'b0;
      cover_full <= 1'b0;
      cover_sim <= 1'b0;
    end else begin
      pushed <= pushed + (push ? 32'd1 : 32'd0);
      popped <= popped + (pop ? 32'd1 : 32'd0);
      if (push && !pop) begin
        if (!have_head) begin
          head <= in_data;
          have_head <= 1'b1;
        end else if (!have_second) begin
          second <= in_data;
          have_second <= 1'b1;
        end
      end else if (!push && pop) begin
        head <= second;
        have_head <= have_second;
        have_second <= 1'b0;
      end else if (push && pop) begin
        if (have_second) begin
          head <= second;
          second <= in_data;
        end else begin
          head <= in_data;
          have_head <= 1'b1;
          have_second <= 1'b0;
        end
      end
      cover_completed <= cover_completed || (push && pop);
      cover_full <= cover_full || (out_valid && !in_ready);
      cover_sim <= cover_sim || (push && pop && out_valid);
    end
  end
  assign property_stable_stall = prev_armed && prev_stalled && (out_data != prev_data);
  assign property_no_fabricated_transfer = armed && (popped > pushed);
  assign property_occupancy_bound = armed && ((pushed - popped) > 32'd2);
  assign property_order = armed && pop && have_head && (out_data != head);
  assign property_reset_flush = armed && post_reset && out_valid;
  assign cover_completed_transfer = cover_completed;
  assign cover_full_state = cover_full;
  assign cover_simultaneous_push_pop = cover_sim;
  assign cover_empty_state = armed && !out_valid;
  assign property_eventual_delivery = armed && out_valid && !out_ready;
endmodule
