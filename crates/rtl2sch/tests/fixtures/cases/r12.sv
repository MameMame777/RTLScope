module oreg (input logic clk, input logic [7:0] d, output logic [7:0] q, output logic v);
  always_ff @(posedge clk) begin q <= d + 8'd1; v <= d[0]; end
endmodule
module r12 (input logic clk, input logic [7:0] a, output logic [7:0] y, output logic vv);
  logic [7:0] w; logic wv;
  oreg u_x (.clk, .d(a), .q(w), .v(wv));
  oreg u_y (.clk, .d(w), .q(y), .v(vv));
endmodule
