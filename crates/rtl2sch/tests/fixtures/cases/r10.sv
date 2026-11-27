module b8 (input logic clk, input logic [7:0] d, output logic [7:0] q);
  logic [7:0] r; always_ff @(posedge clk) r <= d; assign q = r;
endmodule
module r10 (input logic clk, input logic [7:0] a, output logic y);
  logic [7:0] q;
  b8 u_b (.clk, .d(a), .q);
  assign y = q[3] & q[0];
endmodule
