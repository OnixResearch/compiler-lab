#include <core.p4>

header ethernet_h {
    bit<48> dst;
    bit<48> src;
    bit<16> ether_type;
}

header shift_h {
    bit<8> shifted;
    bit<8> truncated;
    bit<8> sliced;
}

struct headers_t {
    ethernet_h ethernet;
    shift_h shift;
}

struct ingress_metadata_t {
    bit<16> port;
    bool drop;
}

struct egress_metadata_t {
    bit<16> port;
    bool drop;
    bool broadcast;
}

parser parse(
    packet_in pkt,
    out headers_t hdr,
    inout ingress_metadata_t ingress,
) {
    state start {
        pkt.extract(hdr.ethernet);
        pkt.extract(hdr.shift);
        transition accept;
    }
}

control ingress(
    inout headers_t hdr,
    inout ingress_metadata_t ingress,
    inout egress_metadata_t egress,
) {
    action drop() {
        ingress.drop = true;
    }

    action forward(bit<16> port) {
        egress.port = port;
    }

    action broadcast() {
        egress.broadcast = true;
    }

    table route {
        key = {
            ingress.port: exact;
        }
        actions = {
            drop;
            forward;
            broadcast;
        }
        default_action = drop;
        const entries = {
            16w0 : forward(16w1);
            16w8 : forward(16w8);
            16w9 : forward(16w9);
            16w7 : broadcast();
        }
    }

    apply {
        route.apply();
    }
}

control egress(
    inout headers_t hdr,
    inout ingress_metadata_t ingress,
    inout egress_metadata_t egress,
) {
    apply {
        hdr.shift.shifted = 8w1 << egress.port;
        hdr.shift.truncated = 8w255 + 8w1;
        hdr.shift.sliced = hdr.shift.shifted[3:0];
    }
}

SoftNPU(
    parse(),
    ingress(),
    egress()
) main;
