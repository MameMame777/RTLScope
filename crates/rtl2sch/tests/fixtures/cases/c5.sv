// symbols the examples and c1..c4 never draw: XNOR, reduce xor/xnor/and/or/bool, sub, neg, shifts (box), lt/le/gt/ge/eqx,
// logic not/or, pmux, SET and ALOAD flip-flop pins, inverted enable, comparison against a constant
module top5(input logic clk, input logic arst_n, input logic set, input logic clr, input logic load,
            input logic [7:0] a, input logic [7:0] b, input logic [1:0] sel, input logic en_n,
            output logic [7:0] d, output logic [7:0] n, output logic x1, output logic x2, output logic x3,
            output logic c1, output logic c2, output logic c3, output logic c4, output logic c5,
            output logic [7:0] p, output logic [7:0] q, output logic [7:0] s, output logic l1, output logic l2, output logic [7:0] xn, output logic c6);
  always_ff @(posedge clk) d <= a - b;
  always_ff @(posedge clk or negedge arst_n)
    if (!arst_n) n <= 8'd0; else n <= -a;
  assign xn = a ~^ b;
  assign c6 = a != b;
  assign x1 = ~^a;
  assign x2 = ^b;
  assign x3 = ~^{a[3:0], b[3:0]};
  assign c1 = a < b;
  assign c2 = a <= 8'd9;
  assign c3 = a > b;
  assign c4 = b >= 8'd200;
  assign c5 = a === b;
  assign l1 = !a[0] || (|b);
  always_comb case (sel)
    2'd0: p = a; 2'd1: p = b; 2'd2: p = a ^ b; default: p = 8'h0;
  endcase
  assign s = a << sel;
  always_ff @(posedge clk or posedge set or posedge clr)
    if (clr) q <= 8'h00; else if (set) q <= 8'hff; else q <= a;
  logic [7:0] r;
  always_ff @(posedge clk or posedge load)
    if (load) r <= b; else if (!en_n) r <= r + 8'd1;
  assign l2 = &a | (^r);
endmodule
