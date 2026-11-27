// The child's parameter has no declared width, so `'1` has none either: an error, not the default.
module fill_unsized #(
    parameter P = 5
) (
    input  logic c,
    output logic o
);
    assign o = c;
endmodule

module fill_override_unknown (
    input  logic clk,
    output logic q
);
    fill_unsized #(.P('1)) u (.c(clk), .o(q));
endmodule
