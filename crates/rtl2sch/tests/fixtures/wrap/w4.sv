// 包みに FF がある top（下りない）。出力を 1 段遅らせる
module w4 (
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
  logic [15:0] inner_tdata;
  axis_proc u_wrap (.*, .m_tdata(inner_tdata));
  always_ff @(posedge clk) m_tdata <= inner_tdata;
endmodule
