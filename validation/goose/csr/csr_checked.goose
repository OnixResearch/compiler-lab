import std;
import os;

var nodes: u32[>..] = [];
type NodeId = u32 in nodes;
var targets: NodeId[>..] = [];
var offsets: (u32 upto targets)[>..] = [];

checkfree fn traversal() -> u64 {
    var total: u64 = 0;
    for v in offsets.len - 1 {
        let start = offsets[v];
        let end = offsets[v + 1];
        assert(start <= end);
        for e in start..end {
            let target = targets[e];
            total += (v as u32) * 10 + nodes[target];
        }
    }
    return total;
}

fn main() {
    var path: u8[>..] = [];
    if arg_count() > 1 { arg(1, path); } else { path.append("/Users/brittonr/git/compiler-lab/validation/goose/csr/csr_input.txt"); }
    var text: u8[>..] = [];
    guard read_file(path, text) else { print("cannot read ", path); exit(2); }
    let tokens = words(text);
    var raw_offsets: u32[7] = [0; 7];
    var raw_targets: u32[12] = [0; 12];
    for i in 7 { let value, ok = parse_int(tokens[i]); if !ok { exit(2); } raw_offsets[i] = value as u32; }
    for i in 12 { let value, ok = parse_int(tokens[7 + i]); if !ok { exit(2); } raw_targets[i] = value as u32; }
    for i in 6 { nodes.push((i as u32) * 3); }
    for i in 12 { targets.push(raw_targets[i] as NodeId); }
    for i in 7 { offsets.push(raw_offsets[i] as (u32 upto targets)); }
    print(traversal());
}
