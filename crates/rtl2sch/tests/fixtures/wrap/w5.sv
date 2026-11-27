// 平らなモジュールを包んだだけの top
module w5 (
  input  logic        clk, rst_n,
  input  logic [7:0]  d,
  output logic [7:0]  q
);
  flat u_wrap (.*);
endmodule
