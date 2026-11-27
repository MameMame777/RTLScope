// comb loop, sync mem, shift reg w/ reset values, neg polarity, nested hierarchy, passthrough, unused
module leaf(input logic clk, input logic rst_n, input logic [3:0] d, input logic en, output logic [3:0] q, output logic [3:0] q2);
  logic [3:0] r;
  logic [3:0] sh;
  always_ff @(posedge clk or negedge rst_n)
    if (!rst_n) begin r <= 4'd5; sh <= 4'd9; end
    else begin if (en) r <= d + r; sh <= {sh[2:0], d[0]}; end
  assign q = r;
  assign q2 = sh;
endmodule

module mid(input logic clk, input logic rst_n, input logic [3:0] d, input logic en, output logic [3:0] q, output logic [3:0] q2);
  leaf u_leaf(.clk(clk), .rst_n(rst_n), .d(d), .en(en), .q(q), .q2(q2));
endmodule

module top(input logic clk, input logic rst_n, input logic [3:0] a, input logic [3:0] b, input logic en,
           input logic [3:0] raddr, input logic [3:0] waddr, output logic [3:0] o1, output logic [3:0] o2,
           output logic [3:0] o3, output logic [3:0] pass, output logic [3:0] rd, output logic lp);
  logic [3:0] x, y;
  // combinational loop
  assign x = (y ^ a);
  assign y = (x & b);
  assign lp = x[0];
  mid u_mid(.clk(clk), .rst_n(rst_n), .d(x), .en(en), .q(o1), .q2(o2));
  (* func = "tagged" *) logic [3:0] t_r;
  always_ff @(posedge clk) t_r <= a + b;
  assign o3 = t_r;
  assign pass = a;
  logic [3:0] mem [0:15];
  logic [3:0] rd_r;
  always_ff @(posedge clk) begin
    if (en) mem[waddr] <= a;
    rd_r <= mem[raddr];
  end
  assign rd = rd_r;
endmodule
