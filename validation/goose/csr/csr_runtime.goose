import std;
import os;

fn main() {
    var path: u8[>..] = [];
    if arg_count() > 1 {
        arg(1, path);
    } else {
        path.append("validation/goose/csr/csr_input.txt");
    }
    var text: u8[>..] = [];
    guard read_file(path, text) else {
        print("cannot read ", path);
        exit(2);
    }
    let tokens = words(text);
    var offsets: u32[7] = [0; 7];
    var targets: u32[12] = [0; 12];
    for i in 7 {
        let value, ok = parse_int(tokens[i]);
        if !ok { exit(2); }
        offsets[i] = value as u32;
    }
    for i in 12 {
        let value, ok = parse_int(tokens[7 + i]);
        if !ok { exit(2); }
        targets[i] = value as u32;
    }
    let t0 = clock();
    var total: u64 = 0;
    for round in 100000000 {
        var sum: u32 = 0;
        for v in 6 {
            let start = offsets[v];
            let end = offsets[v + 1];
            for &target in targets[start..end] {
                sum += (v as u32) * 10 + target;
            }
        }
        total += sum;
    }
    let t1 = clock();
    print(total, ":", targets.len, ":", (t1 - t0) * 1000.0);
}
