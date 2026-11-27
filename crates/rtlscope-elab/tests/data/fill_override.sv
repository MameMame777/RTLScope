// `'0` / `'1` given to a parameter at the instantiation take the width of the
// child's declaration.
module fill_sub #(
    parameter logic [3:0]      P = '0,
    parameter logic [3:0]      Q = 4'h3,
    parameter logic [3:0][1:0] M = 8'h0
) (
    input  logic       c,
    output logic [3:0] o
);
    assign o = P;
endmodule

module fill_override (
    input  logic       clk,
    output logic [3:0] q
);
    fill_sub #(.P('1), .Q('0), .M('1)) u (.c(clk), .o(q));
endmodule
