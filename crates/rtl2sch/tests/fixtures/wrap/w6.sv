// 包みの下に、名前が前方一致する 2 つのインスタンス（u_a と u_ab）がある top
module pair (
  input  logic        clk, rst_n,
  input  logic [7:0]  d,
  output logic [7:0]  q, r
);
  flat u_a  (.clk, .rst_n, .d, .q);
  flat u_ab (.clk, .rst_n, .d(q), .q(r));
endmodule

module w6 (
  input  logic        clk, rst_n,
  input  logic [7:0]  d,
  output logic [7:0]  q, r
);
  pair u_wrap (.*);
endmodule
