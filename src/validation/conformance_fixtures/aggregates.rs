#[derive(Debug, PartialEq)]
struct Packet {
    tag: u8,
    words: [u64; 5],
    pair: (i16, f64),
}

#[inline(never)]
fn transform(mut packet: Packet, tail: (u64, u64, u64)) -> Packet {
    packet.words[4] += tail.0 + tail.1 + tail.2;
    packet.pair.0 = -packet.pair.0;
    packet.pair.1 *= 2.0;
    packet
}

fn main() {
    let packet = transform(
        std::hint::black_box(Packet { tag: 7, words: [1, 2, 3, 4, 5], pair: (-12, 1.25) }),
        std::hint::black_box((10, 20, 30)),
    );
    assert_eq!(packet, Packet { tag: 7, words: [1, 2, 3, 4, 65], pair: (12, 2.5) });
    println!("aggregate:7:65:12:2.5");
}
