// `include を使う小さな RTL（include のフォルダと作業フォルダの試験用）
`include "defs.svh"
module inc_top (
  input  logic              clk,
  input  logic [`WIDTH-1:0] d,
  output logic [`WIDTH-1:0] q
);
  logic [`WIDTH-1:0] r;
  always_ff @(posedge clk) r <= d;
  assign q = r;
endmodule
