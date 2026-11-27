// `'1` takes its value from the declared width: every packed dimension counts, a
// signed type still gets the bit pattern, and 64 bits is the most one value carries.
module fill_widths (
    input  logic       clk,
    output logic [3:0] q
);
    localparam logic [3:0][1:0] MD   = '1;
    localparam logic [3:0][1:0] MZ   = '0;
    localparam logic [1:0][2:0][3:0] M3 = '1;
    localparam logic signed [3:0] S  = '1;
    localparam logic [63:0] W64      = '1;
    always_ff @(posedge clk) q <= 4'd0;
endmodule
