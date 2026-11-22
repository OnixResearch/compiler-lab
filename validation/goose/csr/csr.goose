import std;
import os;

fn main() {
    let offsets: u32[7] = [0, 2, 4, 7, 9, 11, 12];
    let targets: u32[12] = [1, 2, 0, 2, 0, 1, 3, 2, 4, 3, 5, 4];
    var seed_text: u8[>..] = [];
    let seed = if arg_count() > 1 {
        arg(1, seed_text);
        let value, ok = parse_int(seed_text);
        if ok { value } else { 0 }
    } else { 0 };
    let bump = (seed % 3) as u32;
    let t0 = clock();
    var total: u64 = 0;
    for round in 100000000 {
        var sum: u32 = 0;
        for v in 6 {
            let start = offsets[v];
            let end = offsets[v + 1];
            for &target in targets[start..end] {
                sum += (v as u32) * 10 + target + bump;
            }
        }
        total += sum;
    }
    let t1 = clock();
    print(total, ":", targets.len, ":", (t1 - t0) * 1000.0);
}
