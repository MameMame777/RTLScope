// 駆動元の無い出力ポート（定数に固定）。`.` を選んだとき、その出力ポートも描く
module sub(input logic clk, input logic [3:0] d, output logic [3:0] q);
  logic [3:0] r;
  always_ff @(posedge clk) r <= d;
  assign q = r;
endmodule
module k1(input logic clk, input logic [3:0] a, output logic [3:0] y, output logic z);
  sub u_s(.clk, .d(a), .q(y));
  assign z = 1'b0;
endmodule
