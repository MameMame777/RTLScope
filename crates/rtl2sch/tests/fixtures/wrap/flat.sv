// 中にインスタンスが無い（平らな）モジュール
module flat (
  input  logic        clk, rst_n,
  input  logic [7:0]  d,
  output logic [7:0]  q
);
  logic [7:0] a_r, b_r;
  always_ff @(posedge clk or negedge rst_n) begin
    if (!rst_n) begin a_r <= '0; b_r <= '0; end
    else begin a_r <= d; b_r <= a_r + 8'd1; end
  end
  assign q = b_r ^ 8'h55;
endmodule
