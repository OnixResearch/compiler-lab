// A four-entry capacity variant of the belt component.
module belt4 #(parameter WIDTH = 8) (
  input clk,
  input rst,
  input commit_en,
  input c0_valid, input [WIDTH-1:0] c0_data,
  input c1_valid, input [WIDTH-1:0] c1_data,
  input [1:0] r0_sel, input [1:0] r1_sel,
  output r0_valid, output [WIDTH-1:0] r0_data,
  output r1_valid, output [WIDTH-1:0] r1_data
);
  reg [WIDTH-1:0] data0, data1, data2, data3;
  reg v0, v1, v2, v3;

  assign r0_valid = (r0_sel == 0) ? v0 : (r0_sel == 1) ? v1 : (r0_sel == 2) ? v2 : (r0_sel == 3) ? v3 : 1'b0;
  assign r1_valid = (r1_sel == 0) ? v0 : (r1_sel == 1) ? v1 : (r1_sel == 2) ? v2 : (r1_sel == 3) ? v3 : 1'b0;
  assign r0_data = (r0_sel == 0) ? data0 : (r0_sel == 1) ? data1 : (r0_sel == 2) ? data2 : (r0_sel == 3) ? data3 : {WIDTH{1'b0}};
  assign r1_data = (r1_sel == 0) ? data0 : (r1_sel == 1) ? data1 : (r1_sel == 2) ? data2 : (r1_sel == 3) ? data3 : {WIDTH{1'b0}};

  wire insert0 = commit_en && c0_valid;
  wire insert1 = commit_en && c1_valid;
  wire [1:0] inserts = {1'b0, insert0} + {1'b0, insert1};

  always @(posedge clk) begin
    if (rst) begin
      v0 <= 0; v1 <= 0; v2 <= 0; v3 <= 0;
    end else if (inserts != 2'd0) begin
      if (inserts == 2'd1) begin
        v3 <= v2; v2 <= v1; v1 <= v0;
        data3 <= data2; data2 <= data1; data1 <= data0;
      end else begin
        v3 <= v1; v2 <= v0;
        data3 <= data1; data2 <= data0;
      end
      if (insert0) begin v0 <= 1; data0 <= c0_data; end
      else begin v0 <= 0; data0 <= data0; end
      if (insert1) begin
        if (insert0) begin v1 <= 1; data1 <= c1_data; end
        else begin v0 <= 1; data0 <= c1_data; end
      end
    end
  end
endmodule
