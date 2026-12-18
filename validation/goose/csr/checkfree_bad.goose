var targets: u32[>..] = [];
var offsets: u32[>..] = [];

checkfree fn traversal() -> u64 {
    var total: u64 = 0;
    for v in offsets.len - 1 {
        let start = offsets[v];
        let end = offsets[v + 1];
        for &target in targets[start..end] {
            total += (v as u32) * 10 + target;
        }
    }
    return total;
}

fn main() { print(traversal()); }
