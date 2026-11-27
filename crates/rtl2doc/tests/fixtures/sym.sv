// 記号の入った名前・コメントでも、設計書が文字どおりに出ることを確かめる入力。
module sym (
  input  logic        clk,
  input  logic        rst_n,   // reset <b>active</b> low | a | b
  input  logic [7:0]  din,     // data *in* _x_ __y__ `code` [l](http://x) \ $v & <script>alert(1)</script> <enable> &amp; a\|b x](y) ~~z~~ ~w~ www.a.b [^1]
  input  logic [3:0]  addr,
  input  logic        sel,
  output logic [7:0]  dout,
  output logic [7:0]  mout,
  output logic [7:0]  qmux,
  output logic        pass_o,
  output logic [7:0]  lo
);
  // 同期読み出しのメモリ（レイテンシは +2）
  logic [7:0] mem [0:15];
  logic [7:0] rd;
  always_ff @(posedge clk) begin
    mem[addr] <= din;
    rd <= mem[addr];
  end
  assign mout = rd;
  // 機能名が safe() で同じ名前になる 2 つ（a-b と a b）。MUX の選択 sel は制御
  (* func = "a-b" *) logic [7:0] ra;
  (* func = "a b" *) logic [7:0] rb;
  always_ff @(posedge clk) ra <= din;
  always_ff @(posedge clk) rb <= sel ? ra : din;
  // 語の端に _ が来る名前
  logic [7:0] _x_;
  logic [7:0] __y__;
  logic [7:0] \a|b<c>* ;
  always_ff @(posedge clk or negedge rst_n)
    if (!rst_n) _x_ <= 0; else _x_ <= rb;
  always_ff @(posedge clk) \a|b<c>* <= _x_ ^ 8'h5a;
  always_ff @(posedge clk) __y__ <= \a|b<c>* + 8'd1;
  assign dout = __y__;
  assign qmux = rb;
  // 入力ポートがそのまま出力ポートへ（機能の境界の入出力には数えない）
  assign pass_o = sel;
  // 同じ段の FF が互いに依存する（ループ。同じ段なので、レイテンシは足し合わせない）
  logic [7:0] la, lb;
  always_ff @(posedge clk) la <= lb + din;
  always_ff @(posedge clk) lb <= la;
  assign lo = lb;
endmodule
