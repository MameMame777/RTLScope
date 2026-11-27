module leaf #(parameter W=8, parameter K=1) (input logic clk, input logic [W-1:0] a, input logic v, output logic [W-1:0] y, output logic yv);
  logic [W-1:0] r; logic rv;
  always_ff @(posedge clk) begin if (v) r <= a + K; rv <= v; end
  assign y = r ^ a; assign yv = rv;
endmodule
module mid #(parameter W=8) (input logic clk, input logic [W-1:0] a, input logic v, output logic [W-1:0] y, output logic yv);
  logic [W-1:0] y1, y2; logic v1, v2;
  leaf #(.W(W),.K(1)) u_l1 (.clk, .a(a), .v(v), .y(y1), .yv(v1));
  leaf #(.W(W),.K(2)) u_l2 (.clk, .a(y1), .v(v1), .y(y2), .yv(v2));
  logic [W-1:0] m_r;
  always_ff @(posedge clk) if (v2) m_r <= y2 + a;
  assign y = m_r; assign yv = v2 & v;
endmodule
module outer #(parameter W=8) (input logic clk, input logic [W-1:0] a, input logic v, output logic [W-1:0] y, output logic yv);
  logic [W-1:0] ya, yb; logic va, vb;
  mid #(.W(W)) u_m (.clk, .a, .v, .y(ya), .yv(va));
  mid #(.W(W)) u_n (.clk, .a(ya), .v(va), .y(yb), .yv(vb));
  assign y = ya & yb; assign yv = va | vb;
endmodule
module r1 (input logic clk, input logic [7:0] a, input logic v, input logic [7:0] b, output logic [7:0] y, output logic yv, output logic [7:0] z);
  logic [7:0] o1, o2; logic v1, v2;
  outer #(.W(8)) u_o1 (.clk, .a, .v, .y(o1), .yv(v1));
  outer #(.W(8)) u_o2 (.clk, .a(o1 ^ b), .v(v1), .y(o2), .yv(v2));
  logic [7:0] t_r;
  always_ff @(posedge clk) t_r <= (o1 + o2) & {8{v1 & v2}};
  assign y = o2 - b; assign yv = v2; assign z = t_r | (a ^ b);
endmodule
