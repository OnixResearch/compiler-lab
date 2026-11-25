#include <core.p4>
#include <softnpu_mcast.p4>

SoftNPU(
    parse(),
    ingress(),
    egress()
) main;

header h_t {
    bit<16> a;
    bit<16> b;
    bit<16> c;
    bit<16> pad;
}

struct headers_t {
    h_t h;
}

parser parse(
    packet_in pkt,
    out headers_t hdr,
    inout ingress_metadata_t ingress,
) {
    state start {
        pkt.extract(hdr.h);
        transition accept;
    }
}

control ingress(
    inout headers_t hdr,
    inout ingress_metadata_t ingress,
    inout egress_metadata_t egress,
) {
    action add() {
        hdr.h.c = hdr.h.a + hdr.h.b;
    }

    table add_table {
        key = {
            ingress.port: exact;
        }
        actions = {
            add;
            NoAction;
        }
        default_action = NoAction;
    }

    apply {
        add_table.apply();
        egress.port = ingress.port;
    }
}

control egress(
    inout headers_t hdr,
    inout ingress_metadata_t ingress,
    inout egress_metadata_t egress,
) {
    apply { }
}
