// Rows of like things.
//
// A numbered row of the same module written by hand, a `generate` loop of
// instances, and a `generate` loop of processes. Each is one thing written
// several times, and the diagram draws each as one stacked box.
module rows_lane (
    input  logic       clk,
    input  logic [7:0] s_axis_tdata,
    input  logic       s_axis_tvalid,
    output logic       s_axis_tready,
    output logic [7:0] m_axis_tdata,
    output logic       m_axis_tvalid
);
    always_ff @(posedge clk) begin
        m_axis_tdata  <= s_axis_tdata;
        m_axis_tvalid <= s_axis_tvalid;
    end
    assign s_axis_tready = 1'b1;
endmodule

module rows_reg (
    input  logic       clk,
    input  logic [7:0] d,
    output logic [7:0] q
);
    always_ff @(posedge clk) q <= d;
endmodule

module rows (
    input  logic       clk,
    input  logic [7:0] s_axis_tdata,
    input  logic       s_axis_tvalid,
    output logic       s_axis_tready,
    output logic [7:0] m_axis_tdata,
    output logic       m_axis_tvalid,
    output logic [7:0] tap_q,
    output logic [3:0] flags
);
    logic [7:0] data_0, data_1, data_2;
    logic       valid_0, valid_1, valid_2;
    logic       ready_1, ready_2, ready_3;

    rows_lane u_lane_0 (
        .clk(clk),
        .s_axis_tdata(s_axis_tdata), .s_axis_tvalid(s_axis_tvalid),
        .s_axis_tready(s_axis_tready),
        .m_axis_tdata(data_0), .m_axis_tvalid(valid_0)
    );
    rows_lane u_lane_1 (
        .clk(clk),
        .s_axis_tdata(data_0), .s_axis_tvalid(valid_0), .s_axis_tready(ready_1),
        .m_axis_tdata(data_1), .m_axis_tvalid(valid_1)
    );
    rows_lane u_lane_2 (
        .clk(clk),
        .s_axis_tdata(data_1), .s_axis_tvalid(valid_1), .s_axis_tready(ready_2),
        .m_axis_tdata(data_2), .m_axis_tvalid(valid_2)
    );
    rows_lane u_lane_3 (
        .clk(clk),
        .s_axis_tdata(data_2), .s_axis_tvalid(valid_2), .s_axis_tready(ready_3),
        .m_axis_tdata(m_axis_tdata), .m_axis_tvalid(m_axis_tvalid)
    );

    logic [39:0] taps;
    assign taps[7:0] = s_axis_tdata;
    for (genvar i = 0; i < 4; i++) begin : g_pipe
        rows_reg u_reg (.clk(clk), .d(taps[i*8 +: 8]), .q(taps[(i+1)*8 +: 8]));
    end
    assign tap_q = taps[39:32];

    for (genvar i = 0; i < 4; i++) begin : g_flag
        always_ff @(posedge clk) flags[i] <= taps[i*8];
    end
endmodule
