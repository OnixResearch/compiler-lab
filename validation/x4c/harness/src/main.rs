use p4rs::{packet_in, Pipeline};

p4_macro::use_p4!(p4 = "src/add.p4", pipeline_name = "add");

const PORTS: u16 = 4;

fn run_case(name: &str, bytes: &[u8], table: bool, remove: bool) {
    let mut pipeline = main_pipeline::new(PORTS);
    if table {
        pipeline.add_table_entry("ingress.add_table", "add", &0u16.to_le_bytes(), &[], 0);
        if remove {
            pipeline.remove_table_entry("ingress.add_table", &0u16.to_le_bytes());
        }
    }
    let mut pkt = packet_in::new(bytes);
    let out = pipeline.process_packet(0, &mut pkt);
    let packets: Vec<(u16, usize, u16)> = out
        .into_iter()
        .map(|(packet, port)| {
            let c = if packet.header_data.len() >= 6 {
                u16::from_be_bytes(packet.header_data[4..6].try_into().unwrap())
            } else {
                0
            };
            (port, packet.header_data.len(), c)
        })
        .collect();
    let header = packets
        .first()
        .map(|(_, len, c)| format!("{len}:{c}"))
        .unwrap_or_else(|| "drop".to_owned());
    println!("{{\"case\":\"{name}\",\"packets\":{},\"first\":\"{header}\"}}", packets.len());
}

fn main() {
    let name = std::env::args().nth(1).unwrap_or_default();
    let input = [0u8, 1, 0, 3, 0, 0, 0, 0];
    match name.as_str() {
        "accepted" => run_case("accepted", &input, true, false),
        "truncated" => run_case("truncated", &input[..7], true, false),
        "table_miss" => run_case("table_miss", &input, false, false),
        "table_removed" => run_case("table_removed", &input, true, true),
        other => {
            eprintln!("unknown case {other}");
            std::process::exit(2);
        }
    }
}
