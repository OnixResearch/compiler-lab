enum Node { Leaf(i32), Branch(Box<Node>, Box<Node>) }
fn weight(node: &Node) -> i32 {
    match node {
        Node::Leaf(0..=3) => 7,
        Node::Leaf(value) => *value,
        Node::Branch(left, right) => weight(left).wrapping_add(weight(right)),
    }
}
fn main() { let _ = weight(&Node::Branch(Box::new(Node::Leaf(2)), Box::new(Node::Leaf(9)))); }
