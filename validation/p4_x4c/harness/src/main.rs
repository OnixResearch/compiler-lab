#![allow(clippy::needless_update)]
use bitvec::field::BitField;
use p4rs::packet_in;

include!("gen.rs");

const PACKET: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0xaa, 0x00,
    0x00,
];

fn shifted(headers: &headers_t) -> u8 {
    headers.shift.shifted.load_le::<u8>()
}

fn truncated(headers: &headers_t) -> u8 {
    headers.shift.truncated.load_le::<u8>()
}

fn outcomes(port: u16, packet: &[u8]) -> Vec<(u16, u8, u8)> {
    let mut pipeline = main_pipeline::new(4);
    let mut pkt = packet_in::new(packet);
    pipeline
        .process_packet_headers(port, &mut pkt)
        .into_iter()
        .map(|(headers, out)| (out, shifted(&headers), truncated(&headers)))
        .collect()
}

fn main() {
    let malformed = std::env::args().any(|arg| arg == "malformed");
    if malformed {
        let parsed = outcomes(0, &PACKET[..10]);
        println!("malformed returned {parsed:?}");
        return;
    }
    let cases: Vec<(u16, Vec<(u16, u8, u8)>)> = vec![
        (0, vec![(1, 2, 0)]),
        (8, vec![(8, 0, 0)]),
        (9, vec![(9, 0, 0)]),
        (5, vec![]),
    ];
    let mut failed = false;
    for (port, expected) in cases {
        let observed = outcomes(port, &PACKET);
        if observed == expected {
            println!("ok port {port} {observed:?}");
        } else {
            println!("mismatch port {port} expected {expected:?} observed {observed:?}");
            failed = true;
        }
    }
    if failed {
        std::process::exit(1);
    }
    println!("oracle ok");
}
