// latch, async set/reset FF, const-driven FF, MUX with const, pmux, inout-free; FF Q partially named
module top3(input logic clk, input logic arst, input logic [1:0] sel, input logic [7:0] a, input logic [7:0] b, output logic [7:0] y, output logic [7:0] z, output logic k);
  logic [7:0] r, c;
  always_ff @(posedge clk or posedge arst)
    if (arst) r <= 8'hff; else r <= a;
  always_ff @(posedge clk) c <= 8'd3;
  logic [7:0] m;
  always_comb case (sel)
    2'd0: m = a; 2'd1: m = b; 2'd2: m = r; default: m = 8'h00;
  endcase
  logic l;
  always_latch if (clk) l = a[0];
  assign y = m + c;
  assign z = {r[3:0], c[7:4]};
  assign k = l;
endmodule
