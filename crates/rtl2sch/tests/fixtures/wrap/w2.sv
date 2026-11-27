// w1 をさらに包んだ top（2 段）
module w2 (
  input  logic         clk, rst_n,
  input  logic         start, stop,
  input  logic [7:0]   gain,
  input  logic [15:0]  offset,
  input  logic [15:0]  s_tdata,
  input  logic         s_tlast, s_tvalid,
  output logic         s_tready,
  output logic [15:0]  m_tdata,
  output logic         m_tlast, m_tvalid,
  input  logic         m_tready,
  output logic [7:0]   pkt_cnt
);
  w1 u_outer (.*);
endmodule
