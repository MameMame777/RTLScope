// 帰還が親の加算器を通る 2 つのインスタンス（u_a.q と u_b.q が 1 つのループ）。片方だけ選んでも ⟲ が付く
module acc(input logic clk, input logic [3:0] d, output logic [3:0] q);
  always_ff @(posedge clk) q <= d;
endmodule
module l1(input logic clk, input logic [3:0] a, output logic [3:0] y);
  logic [3:0] fb, w;
  acc u_a(.clk, .d(a + fb), .q(w));
  acc u_b(.clk, .d(w), .q(fb));
  assign y = fb;
endmodule
