// 入力ポートの票の重み（data = 2、control = 1）を確かめる。
// en は ra（機能 ctl）の EN（control）と rb（機能 dat）の D（data）へ、en2 はその逆へつながる。
// 重みが同じだと同点になって最初の接続先に決まるので、どちらの順でセルが並んでも、片方の入力ポートは取り違える。
module top4(input logic clk, input logic en, input logic en2, output logic [3:0] oa, output logic [3:0] ob);
  (* func = "ctl" *) logic [3:0] ra;
  (* func = "dat" *) logic [3:0] rb;
  always_ff @(posedge clk) begin
    if (en)  ra <= {4{en2}};
    if (en2) rb <= {4{en}};
  end
  assign oa = ra;
  assign ob = rb;
endmodule
