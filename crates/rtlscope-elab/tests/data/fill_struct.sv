// `'1` in a struct is not given the member's width as if it were the declaration's;
// an enum's base type is the declaration's own width.
module fill_struct (
    input  logic       clk,
    output logic [3:0] q
);
    localparam struct packed {logic [3:0] a; logic [3:0] b;} ST = '1;
    localparam enum logic [1:0] {A, B} E = '1;
    always_ff @(posedge clk) q <= 4'd0;
endmodule
