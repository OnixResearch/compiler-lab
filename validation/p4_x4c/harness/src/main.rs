#![allow(clippy::needless_update)]
use bitvec::field::BitField;
use p4rs::packet_in;

include!("gen.rs");

const PACKET: [u8; 21] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0xaa, 0x00,
    0x00, 0x5a, 0xde, 0xad, 0xbe, 0xef,
];

/// The forwarded packet preserves the bytes after the parsed headers.
fn payload(port: u16) -> Vec<u8> {
    let mut pipeline = main_pipeline::new(4);
    let mut pkt = packet_in::new(&PACKET);
    pipeline
        .process_packet(port, &mut pkt)
        .into_iter()
        .flat_map(|(packet, _)| packet.payload_data.iter().copied())
        .collect()
}

fn shifted(headers: &headers_t) -> u8 {
    headers.shift.shifted.load_le::<u8>()
}

fn truncated(headers: &headers_t) -> u8 {
    headers.shift.truncated.load_le::<u8>()
}

/// The slice [3:0] keeps the low nibble of the shifted field.
fn sliced(headers: &headers_t) -> u8 {
    headers.shift.sliced.load_le::<u8>()
}

fn outcomes(port: u16, packet: &[u8]) -> Vec<(u16, u8, u8, u8)> {
    let mut pipeline = main_pipeline::new(4);
    let mut pkt = packet_in::new(packet);
    pipeline
        .process_packet_headers(port, &mut pkt)
        .into_iter()
        .map(|(headers, out)| (out, shifted(&headers), truncated(&headers), sliced(&headers)))
        .collect()
}

/// The p4rs field convention loads u8 elements little-endian, so the packet
/// bytes 0x00, 0xaa decode as the ether type 0x00aa in network order.
fn ether_type(headers: &headers_t) -> u16 {
    headers.ethernet.ether_type.load_le::<u16>()
}

fn outcomes_on(mut pipeline: main_pipeline, port: u16) -> Vec<(u16, u8, u8, u8)> {
    let mut pkt = packet_in::new(&PACKET);
    pipeline
        .process_packet_headers(port, &mut pkt)
        .into_iter()
        .map(|(headers, out)| (out, shifted(&headers), truncated(&headers), sliced(&headers)))
        .collect()
}

fn malformed() -> usize {
    let mut pipeline = main_pipeline::new(4);
    let mut pkt = packet_in::new(&PACKET[..10]);
    pipeline.process_packet_headers(0, &mut pkt).len()
}

fn table_mode() {
    let mut pipeline = main_pipeline::new(4);
    assert!(outcomes_on(main_pipeline::new(4), 5).is_empty(), "baseline port 5 drops");
    pipeline.add_ingress_route_entry("forward", &5u16.to_le_bytes(), &2u16.to_le_bytes(), 0);
    assert_eq!(outcomes_on(main_pipeline::new(4), 5).len(), 0, "a fresh pipeline has no entry");
    assert_eq!(outcomes_on(pipeline, 5), vec![(2, 4, 0, 4)], "the added entry forwards");
    println!("table add ok");
    let mut pipeline = main_pipeline::new(4);
    pipeline.add_ingress_route_entry("forward", &5u16.to_le_bytes(), &2u16.to_le_bytes(), 0);
    pipeline.remove_ingress_route_entry(&5u16.to_le_bytes());
    assert_eq!(outcomes_on(pipeline, 5).len(), 0, "the removed entry drops");
    println!("table remove ok");
    let mut pipeline = main_pipeline::new(4);
    pipeline.clear_ingress_route_entries();
    assert_eq!(outcomes_on(pipeline, 0).len(), 0, "a cleared table drops");
    println!("table clear ok");
    let mut pipeline = main_pipeline::new(4);
    pipeline.remove_ingress_route_entry(&0u16.to_le_bytes());
    assert_eq!(outcomes_on(pipeline, 0).len(), 0, "the removed const entry drops");
    println!("table const remove ok");
    let mut pipeline = main_pipeline::new(4);
    pipeline.add_ingress_route_entry("forward", &5u16.to_le_bytes(), &2u16.to_le_bytes(), 0);
    assert_eq!(pipeline.get_ingress_route_entries().len(), 5, "four const entries plus one");
    println!("table get ok");
    let mut pipeline = main_pipeline::new(4);
    pipeline.add_table_entry("no_such_table", "forward", &5u16.to_le_bytes(), &2u16.to_le_bytes(), 0);
    assert_eq!(outcomes_on(pipeline, 0), vec![(1, 2, 0, 2)], "an unknown table id is ignored");
    println!("unknown table id ok");
    println!("table ok");
}

fn management_mode() {
    let mut pipeline = main_pipeline::new(4);
    assert_eq!(pipeline.get_table_ids(), vec!["ingress.route"]);
    assert_eq!(
        pipeline.get_table_entries("ingress.route").map(|entries| entries.len()),
        Some(4),
        "the const entries are visible"
    );
    assert!(
        pipeline.get_table_entries("missing").is_none(),
        "an unknown table has no entry list"
    );
    pipeline.add_table_entry(
        "ingress.route",
        "forward",
        &5u16.to_le_bytes(),
        &2u16.to_le_bytes(),
        0,
    );
    assert_eq!(
        pipeline.get_table_entries("ingress.route").map(|entries| entries.len()),
        Some(5),
        "the added entry is visible"
    );
    assert!(!pipeline.clear_table_entries("missing"), "an unknown table clear reports false");
    assert!(
        pipeline.clear_table_entries("ingress.route"),
        "the known table clear reports true"
    );
    assert_eq!(
        pipeline.get_table_entries("ingress.route").map(|entries| entries.len()),
        Some(0),
        "the clear empties only the requested table"
    );
    println!("management ok");
}

fn main() {
    let malformed_only = std::env::args().any(|arg| arg == "malformed");
    if malformed_only {
        let parsed = malformed();
        if parsed == 0 {
            println!("malformed rejected");
        } else {
            println!("malformed parsed {parsed}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().any(|arg| arg == "unknown-action") {
        let mut pipeline = main_pipeline::new(4);
        pipeline.add_ingress_route_entry("no_such_action", &5u16.to_le_bytes(), &2u16.to_le_bytes(), 0);
        println!("unknown action returned");
        return;
    }
    if std::env::args().any(|arg| arg == "table") {
        table_mode();
        return;
    }
    if std::env::args().any(|arg| arg == "management") {
        management_mode();
        return;
    }
    let cases: Vec<(u16, Vec<(u16, u8, u8, u8)>)> = vec![
        (0, vec![(1, 2, 0, 2)]),
        (8, vec![(8, 0, 0, 0)]),
        (9, vec![(9, 0, 0, 0)]),
        (5, vec![]),
        (
            7,
            vec![(0, 1, 0, 1), (1, 2, 0, 2), (2, 4, 0, 4), (3, 8, 0, 8)],
        ),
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
    let mut pipeline = main_pipeline::new(4);
    let mut pkt = packet_in::new(&PACKET);
    let parsed = pipeline.process_packet_headers(0, &mut pkt);
    let read_type = parsed.first().map(|(headers, _)| ether_type(headers)).unwrap_or(0);
    if read_type == 0x00aa {
        println!("ok ether type {read_type:#06x}");
    } else {
        println!("mismatch ether type {read_type:#06x}");
        failed = true;
    }
    let forwarded = payload(0);
    if forwarded == vec![0xde, 0xad, 0xbe, 0xef] {
        println!("ok payload {forwarded:02x?}");
    } else {
        println!("mismatch payload {forwarded:02x?}");
        failed = true;
    }
    if failed {
        std::process::exit(1);
    }
    println!("oracle ok");
}
