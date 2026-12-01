//! An independent reader for the producer's total-I64 graphs and fold certificates.
//!
//! The pilot does not run producer code. This module parses the admitted `ngraph-ir/0`
//! text subset, evaluates it with wrapping 64-bit arithmetic, and replays
//! `fold-add-constants` certificate steps against the parsed endpoints.
//! The replay and the rule soundness argument are trusted compiler-lab code.
//! No theorem binds them to the producer's checker or its Lean model.

use serde::{Deserialize, Serialize};

/// The only graph header that the admitted subset reads.
pub(super) const GRAPH_HEADER: &str = "ngraph-ir/0 ngraph-i64/0";
/// The certificate envelope that the producer exports beside its graph pair.
pub(super) const CERTIFICATE_SCHEMA: &str = "ngraph-certificate-pair/v1";
/// The legacy rule set that the independent replay admits.
pub(super) const FOLD_REVISION: &str = "ngraph-cert/0";
/// The extended rule set that adds shared-XOR cancellation.
pub(super) const ALGEBRA_REVISION: &str = "ngraph-cert/3";
/// The only rule that the independent replay admits.
pub(super) const FOLD_RULE: &str = "fold-add-constants";
/// The shared-XOR cancellation rule in `ngraph-cert/3`.
pub(super) const XOR_RULE: &str = "cancel-shared-xor";
/// The node bound keeps parser and evaluator work small.
const MAX_NODES: usize = 4096;
/// The producer's declared step bound for one `ngraph-cert/0` derivation.
const MAX_STEPS: usize = 64;
/// The producer's declared step bound for one `ngraph-cert/3` derivation.
const ALGEBRA_MAX_STEPS: usize = 256;
/// The subject kinds that the producer's graph format names.
const SUBJECT_KINDS: [&str; 4] = ["authored", "authored-nickel", "extracted", "captured"];

/// One node of the admitted subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub(super) enum Node {
    Input { slot: u8 },
    Const { bits: u64 },
    Add { left: usize, right: usize },
    Sub { left: usize, right: usize },
    Mul { left: usize, right: usize },
    Xor { left: usize, right: usize },
}

/// A parsed graph: two input slots, a node table, and one selected output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Graph {
    pub(super) subject: String,
    pub(super) nodes: Vec<Node>,
    pub(super) output: usize,
}

impl Graph {
    /// Parse the admitted text subset. Every other line is a refusal.
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let text =
            std::str::from_utf8(bytes).map_err(|_| "The graph text is not UTF-8".to_owned())?;
        let body = text
            .strip_suffix('\n')
            .ok_or_else(|| "The graph text does not end with one line feed".to_owned())?;
        let mut lines = body
            .split('\n')
            .enumerate()
            .map(|(index, line)| (index + 1, line));
        let (_, header) = lines.next().ok_or("The graph text is empty")?;
        if header != GRAPH_HEADER {
            return Err(format!(
                "The graph header is {header:?}, and the admitted subset reads {GRAPH_HEADER:?}"
            ));
        }
        let (number, subject) = lines
            .next()
            .ok_or_else(|| "The graph text has no subject line".to_owned())?;
        subject_reason(subject).map_err(|reason| format!("Line {number}: {reason}"))?;
        for slot in 0..2 {
            let (number, line) = lines
                .next()
                .ok_or_else(|| format!("The graph text declares {slot} of two input slots"))?;
            if line != "slot input i64" {
                return Err(format!(
                    "Line {number} is {line:?}, and the admitted subset needs two `slot input i64` lines"
                ));
            }
        }
        let mut nodes = Vec::new();
        let mut inputs = [false; 2];
        let mut output = None;
        for (number, line) in lines {
            if output.is_some() {
                return Err(format!("Line {number} follows the output line"));
            }
            if let Some(reference) = line.strip_prefix("out ") {
                let node = node_reference(reference, nodes.len())
                    .map_err(|reason| format!("Line {number}: {reason}"))?;
                output = Some(node);
                continue;
            }
            if nodes.len() == MAX_NODES {
                return Err(format!("The graph exceeds the {MAX_NODES}-node bound"));
            }
            let node = parse_node(line, nodes.len(), &mut inputs)
                .map_err(|reason| format!("Line {number}: {reason}"))?;
            nodes.push(node);
        }
        if inputs != [true, true] {
            return Err("The graph does not define both input slots".to_owned());
        }
        let output = output.ok_or_else(|| "The graph selects no output".to_owned())?;
        Ok(Self {
            subject: subject.to_owned(),
            nodes,
            output,
        })
    }

    /// Evaluate the selected output with wrapping 64-bit arithmetic.
    pub(super) fn evaluate(&self, inputs: [u64; 2]) -> u64 {
        let mut values: Vec<u64> = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            let value = match *node {
                Node::Input { slot } => inputs[usize::from(slot)],
                Node::Const { bits } => bits,
                Node::Add { left, right } => values[left].wrapping_add(values[right]),
                Node::Sub { left, right } => values[left].wrapping_sub(values[right]),
                Node::Mul { left, right } => values[left].wrapping_mul(values[right]),
                Node::Xor { left, right } => values[left] ^ values[right],
            };
            values.push(value);
        }
        values[self.output]
    }

    /// Count the arithmetic nodes that a lowering computes once each.
    pub(super) fn arithmetic_nodes(&self) -> usize {
        self.nodes
            .iter()
            .filter(|node| matches!(node, Node::Add { .. } | Node::Sub { .. } | Node::Mul { .. }
                | Node::Xor { .. }))
            .count()
    }

    /// The subject kind, such as `authored` or `extracted`, from the subject line.
    pub(super) fn subject_kind(&self) -> &str {
        self.subject.split(' ').nth(1).unwrap_or("")
    }

    /// Return the first node index where two graphs differ, if any.
    fn first_difference(&self, other: &Self) -> Option<String> {
        if self.subject != other.subject {
            return Some("the subject line".to_owned());
        }
        for (index, (left, right)) in self.nodes.iter().zip(&other.nodes).enumerate() {
            if left != right {
                return Some(format!("node {index}"));
            }
        }
        if self.nodes.len() != other.nodes.len() {
            return Some("the node count".to_owned());
        }
        (self.output != other.output).then(|| "the output".to_owned())
    }
}

fn subject_reason(line: &str) -> Result<(), String> {
    let words: Vec<&str> = line.split(' ').collect();
    let well_formed = words.len() == 5
        && words[0] == "subject"
        && SUBJECT_KINDS.contains(&words[1])
        && words[2].len() == 64
        && words[2].bytes().all(|byte| byte.is_ascii_hexdigit())
        && words[3] == "closure"
        && !words[4].is_empty();
    if well_formed {
        Ok(())
    } else {
        Err(format!(
            "{line:?} is not a `subject <kind> <64 hex> closure <ids>` line"
        ))
    }
}

fn node_reference(text: &str, defined: usize) -> Result<usize, String> {
    let digits = text
        .strip_prefix('%')
        .ok_or_else(|| format!("{text:?} is not a node reference"))?;
    let canonical = !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'));
    if !canonical {
        return Err(format!("{text:?} is not a canonical node reference"));
    }
    let node: usize = digits
        .parse()
        .map_err(|_| format!("{text:?} is outside the node range"))?;
    if node >= defined {
        return Err(format!(
            "{text:?} does not name an earlier node, so the graph is not acyclic"
        ));
    }
    Ok(node)
}

fn parse_node(line: &str, index: usize, inputs: &mut [bool; 2]) -> Result<Node, String> {
    let (destination, operation) = line
        .split_once(" = ")
        .ok_or_else(|| format!("{line:?} is outside the admitted subset"))?;
    if destination != format!("%{index}") {
        return Err(format!(
            "{destination:?} is not the sequential node name %{index}"
        ));
    }
    let words: Vec<&str> = operation.split(' ').collect();
    match words.as_slice() {
        ["input", slot] => {
            let slot = match *slot {
                "0" => 0_u8,
                "1" => 1_u8,
                other => return Err(format!("Input slot {other:?} is outside the two-slot ABI")),
            };
            let seen = &mut inputs[usize::from(slot)];
            if *seen {
                return Err(format!("Input slot {slot} repeats"));
            }
            *seen = true;
            Ok(Node::Input { slot })
        }
        ["const", "i64", literal] => Ok(Node::Const {
            bits: signed_decimal(literal)?,
        }),
        [opcode @ ("i64.add" | "i64.sub" | "i64.mul" | "i64.xor"), left, right] => {
            let left = node_reference(left, index)?;
            let right = node_reference(right, index)?;
            Ok(match *opcode {
                "i64.add" => Node::Add { left, right },
                "i64.sub" => Node::Sub { left, right },
                "i64.mul" => Node::Mul { left, right },
                _ => Node::Xor { left, right },
            })
        }
        [opcode, ..] => Err(format!(
            "The operation {opcode:?} is outside the Input, Const, and wrapping Add, Sub, Mul, and Xor subset"
        )),
        [] => Err("The node has no operation".to_owned()),
    }
}

/// Read one canonical signed decimal i64 literal as its exact bits.
fn signed_decimal(text: &str) -> Result<u64, String> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let canonical = !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
        && text != "-0";
    if !canonical {
        return Err(format!(
            "{text:?} is not a canonical signed decimal i64 literal"
        ));
    }
    text.parse::<i64>()
        .map(i64::cast_unsigned)
        .map_err(|_| format!("{text:?} is outside the i64 range"))
}

/// Read one `0x` literal with exactly sixteen hexadecimal digits.
pub(super) fn hex_word(text: &str) -> Result<u64, String> {
    let digits = text
        .strip_prefix("0x")
        .filter(|digits| digits.len() == 16 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| format!("{text:?} is not a 0x word with sixteen hexadecimal digits"))?;
    u64::from_str_radix(digits, 16).map_err(|_| format!("{text:?} is not a 64-bit word"))
}

/// Write one word in the exact transport form that reports use.
pub(super) fn word(value: u64) -> String {
    format!("0x{value:016X}")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CertificateFile {
    schema: String,
    revision: String,
    left: String,
    right: String,
    #[serde(default)]
    prune: bool,
    steps: Vec<StepRecord>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StepRecord {
    rule: String,
    node: usize,
    operands: [usize; 2],
    #[serde(default)]
    aux: Option<usize>,
    first_bits: String,
    second_bits: String,
    claimed: String,
}

/// Why the replay did not establish the rewrite relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The certificate names a format, revision, or rule outside the replay profile.
    Unsupported(String),
    /// The certificate is malformed, bound to other endpoints, or its steps do not hold.
    Refused(String),
}

impl Refusal {
    pub(super) fn detail(&self) -> &str {
        match self {
            Self::Unsupported(detail) | Self::Refused(detail) => detail,
        }
    }
}

/// The endpoint identities and revision that a certificate must name.
pub(super) struct Binding<'a> {
    pub(super) revision: &'a str,
    pub(super) left: &'a str,
    pub(super) right: &'a str,
}

/// The accepted replay: its step count and the folded nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Replay {
    pub(super) steps: usize,
    pub(super) folded_nodes: Vec<usize>,
    pub(super) rewired_nodes: Vec<usize>,
}

/// Replay one `ngraph-cert/0` or `ngraph-cert/3` derivation against the parsed endpoints.
///
/// Each premise reads the current replayed graph: a fold adds two earlier constants with the
/// recorded bits, and the claim is their wrapping sum. A shared-XOR cancellation requires
/// `node = xor(a, inner)` and `inner = xor(aux, a)`, then rewires every use of `node` to `aux`
/// without replacing the node itself. A `ngraph-cert/3` derivation may end with the producer's
/// creation-order prune. The replayed graph must equal the candidate graph exactly.
pub(super) fn replay_certificate(
    original: &Graph,
    candidate: &Graph,
    bytes: &[u8],
    binding: &Binding<'_>,
) -> Result<Replay, Refusal> {
    let certificate: CertificateFile = serde_json::from_slice(bytes)
        .map_err(|error| Refusal::Refused(format!("The certificate is malformed: {error}")))?;
    if certificate.schema != CERTIFICATE_SCHEMA {
        return Err(Refusal::Unsupported(format!(
            "The certificate schema is {:?}, and the replay reads {CERTIFICATE_SCHEMA:?}",
            certificate.schema
        )));
    }
    if certificate.revision != binding.revision {
        return Err(Refusal::Unsupported(format!(
            "The certificate names revision {:?}, and the contract freezes {:?}",
            certificate.revision, binding.revision
        )));
    }
    let algebra = certificate.revision == ALGEBRA_REVISION;
    if !algebra && certificate.revision != FOLD_REVISION {
        return Err(Refusal::Unsupported(format!(
            "The certificate names revision {:?}, and the replay admits {FOLD_REVISION:?} and {ALGEBRA_REVISION:?}",
            certificate.revision
        )));
    }
    for (side, named, expected) in [
        ("left", &certificate.left, binding.left),
        ("right", &certificate.right, binding.right),
    ] {
        if named != expected {
            return Err(Refusal::Refused(format!(
                "The certificate {side} endpoint names {named}, and the bound {side} graph is {expected}"
            )));
        }
    }
    let bound = if algebra { ALGEBRA_MAX_STEPS } else { MAX_STEPS };
    if certificate.steps.len() > bound {
        return Err(Refusal::Refused(format!(
            "The certificate holds {} steps, and the bound is {bound}",
            certificate.steps.len()
        )));
    }
    let mut replayed = original.clone();
    let mut folded_nodes = Vec::with_capacity(certificate.steps.len());
    let mut rewired_nodes = Vec::with_capacity(certificate.steps.len());
    let mut last = None;
    for (position, step) in certificate.steps.iter().enumerate() {
        if step.rule != FOLD_RULE && !(algebra && step.rule == XOR_RULE) {
            return Err(Refusal::Unsupported(format!(
                "Step {position} names rule {:?}, and the replay admits {FOLD_RULE:?}{} only",
                step.rule,
                if algebra { format!(" and {XOR_RULE:?}") } else { String::new() }
            )));
        }
        if last.is_some_and(|last| last >= step.node) {
            return Err(Refusal::Refused(format!(
                "Step {position} names node {}, and step nodes must strictly increase",
                step.node
            )));
        }
        last = Some(step.node);
        match step.rule.as_str() {
            FOLD_RULE => {
                let premise = fold_premise(&replayed, step)
                    .map_err(|reason| Refusal::Refused(format!("Step {position}: {reason}")))?;
                replayed.nodes[step.node] = Node::Const { bits: premise };
                folded_nodes.push(step.node);
            }
            XOR_RULE => {
                let surviving = xor_premise(&replayed, step)
                    .map_err(|reason| Refusal::Refused(format!("Step {position}: {reason}")))?;
                rewire_references(&mut replayed, step.node, surviving);
                rewired_nodes.push(step.node);
            }
            _ => unreachable!("the rule was checked above"),
        }
    }
    if algebra && certificate.prune {
        prune_unreachable(&mut replayed);
    }
    if let Some(difference) = replayed.first_difference(candidate) {
        return Err(Refusal::Refused(format!(
            "The replayed graph differs from the candidate graph at {difference}"
        )));
    }
    Ok(Replay {
        steps: certificate.steps.len(),
        folded_nodes,
        rewired_nodes,
    })
}

/// Check one shared-XOR premise against the current graph and return the surviving node.
fn xor_premise(graph: &Graph, step: &StepRecord) -> Result<usize, String> {
    let node = graph
        .nodes
        .get(step.node)
        .ok_or_else(|| format!("node {} is outside the replayed graph", step.node))?;
    let [first, inner] = step.operands;
    if *node
        != (Node::Xor {
            left: first,
            right: inner,
        })
    {
        return Err(format!(
            "node {} is not the exclusive or of nodes {first} and {inner}",
            step.node
        ));
    }
    let surviving = step
        .aux
        .ok_or_else(|| "the step names no surviving node".to_owned())?;
    if surviving >= step.node {
        return Err(format!(
            "the surviving node {surviving} is not earlier than node {}",
            step.node
        ));
    }
    match graph.nodes.get(inner) {
        Some(Node::Xor {
            left,
            right,
        }) if *left == surviving && *right == first => {}
        _ => {
            return Err(format!(
                "node {inner} is not the exclusive or of nodes {surviving} and {first}"
            ))
        }
    }
    for recorded in [&step.first_bits, &step.second_bits, &step.claimed] {
        if hex_word(recorded)? != 0 {
            return Err("the XOR step records a nonzero bit field".to_owned());
        }
    }
    Ok(surviving)
}

/// Rewire every use of `from` to `to` and keep the replaced node itself in place.
fn rewire_references(graph: &mut Graph, from: usize, to: usize) {
    let replace = |node| if node == from { to } else { node };
    for node in &mut graph.nodes {
        *node = match *node {
            Node::Add { left, right } => Node::Add {
                left: replace(left),
                right: replace(right),
            },
            Node::Sub { left, right } => Node::Sub {
                left: replace(left),
                right: replace(right),
            },
            Node::Mul { left, right } => Node::Mul {
                left: replace(left),
                right: replace(right),
            },
            Node::Xor { left, right } => Node::Xor {
                left: replace(left),
                right: replace(right),
            },
            other => other,
        };
    }
    graph.output = replace(graph.output);
}

/// Remove unreachable non-interface nodes in creation order, as the producer's prune does.
fn prune_unreachable(graph: &mut Graph) {
    let mut live = vec![false; graph.nodes.len()];
    let mut work = vec![graph.output];
    work.extend(
        graph
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| matches!(node, Node::Input { .. }).then_some(index)),
    );
    while let Some(index) = work.pop() {
        if index >= live.len() || std::mem::replace(&mut live[index], true) {
            continue;
        }
        match graph.nodes[index] {
            Node::Input { .. } | Node::Const { .. } => {}
            Node::Add { left, right }
            | Node::Sub { left, right }
            | Node::Mul { left, right }
            | Node::Xor { left, right } => {
                work.push(left);
                work.push(right);
            }
        }
    }
    let mut mapping = vec![None; graph.nodes.len()];
    let mut nodes = Vec::with_capacity(graph.nodes.len());
    for (old, node) in graph.nodes.iter().copied().enumerate() {
        if live[old] {
            mapping[old] = Some(nodes.len());
            nodes.push(node);
        }
    }
    let Some(output) = mapping.get(graph.output).copied().flatten() else {
        return;
    };
    let remap = |node: usize| mapping.get(node).copied().flatten().unwrap_or(node);
    for node in &mut nodes {
        *node = match *node {
            Node::Add { left, right } => Node::Add {
                left: remap(left),
                right: remap(right),
            },
            Node::Sub { left, right } => Node::Sub {
                left: remap(left),
                right: remap(right),
            },
            Node::Mul { left, right } => Node::Mul {
                left: remap(left),
                right: remap(right),
            },
            Node::Xor { left, right } => Node::Xor {
                left: remap(left),
                right: remap(right),
            },
            other => other,
        };
    }
    graph.nodes = nodes;
    graph.output = output;
}

/// Check one fold premise against the current graph and return the claimed bits.
fn fold_premise(original: &Graph, step: &StepRecord) -> Result<u64, String> {
    let node = original
        .nodes
        .get(step.node)
        .ok_or_else(|| format!("node {} is outside the original graph", step.node))?;
    let [first, second] = step.operands;
    if *node
        != (Node::Add {
            left: first,
            right: second,
        })
    {
        return Err(format!(
            "node {} is not the addition of nodes {first} and {second}",
            step.node
        ));
    }
    let mut bits = [0_u64; 2];
    for (index, (operand, recorded)) in [(first, &step.first_bits), (second, &step.second_bits)]
        .into_iter()
        .enumerate()
    {
        let recorded = hex_word(recorded)?;
        match original.nodes[operand] {
            Node::Const { bits: actual } if actual == recorded => bits[index] = actual,
            Node::Const { bits: actual } => {
                return Err(format!(
                    "operand node {operand} holds {}, and the step records {}",
                    word(actual),
                    word(recorded)
                ));
            }
            _ => return Err(format!("operand node {operand} is not a constant")),
        }
    }
    let claimed = hex_word(&step.claimed)?;
    let sum = bits[0].wrapping_add(bits[1]);
    if claimed != sum {
        return Err(format!(
            "the step claims {}, and the wrapping sum is {}",
            word(claimed),
            word(sum)
        ));
    }
    Ok(claimed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: &str = "ngraph-ir/0 ngraph-i64/0\nsubject authored 3e9521c9ef5e3dc4000000000000000000000000000000000000000000000000 closure -\nslot input i64\nslot input i64\n%0 = input 0\n%1 = input 1\n%2 = const i64 3\n%3 = const i64 5\n%4 = i64.add %2 %3\n%5 = i64.mul %0 %4\n%6 = i64.add %5 %1\n%7 = i64.add %6 %2\n%8 = i64.add %7 %3\nout %8\n";
    const LEFT: &str = "f4f71828f4dd4f69000000000000000000000000000000000000000000000000";
    const RIGHT: &str = "0e3aa91e0be07cae000000000000000000000000000000000000000000000000";

    fn rewritten() -> String {
        ORIGINAL.replace("%4 = i64.add %2 %3", "%4 = const i64 8")
    }

    fn certificate(claimed: &str) -> String {
        format!(
            "{{\"schema\": \"ngraph-certificate-pair/v1\", \"revision\": \"ngraph-cert/0\", \"left\": \"{LEFT}\", \"right\": \"{RIGHT}\", \"steps\": [{{\"rule\": \"fold-add-constants\", \"node\": 4, \"operands\": [2, 3], \"first_bits\": \"0x0000000000000003\", \"second_bits\": \"0x0000000000000005\", \"claimed\": \"{claimed}\"}}]}}"
        )
    }

    fn binding() -> Binding<'static> {
        Binding {
            revision: "ngraph-cert/0",
            left: LEFT,
            right: RIGHT,
        }
    }

    #[test]
    fn the_admitted_subset_evaluates_with_wrapping_arithmetic() {
        let graph = Graph::parse(ORIGINAL.as_bytes()).unwrap();
        assert_eq!(graph.nodes.len(), 9);
        assert_eq!(graph.arithmetic_nodes(), 5);
        assert_eq!(graph.evaluate([0, 0]), 8);
        assert_eq!(
            graph.evaluate([1 << 63, u64::MAX >> 1]),
            0x8000_0000_0000_0007
        );
        let wrapping = "ngraph-ir/0 ngraph-i64/0\nsubject authored 3e9521c9ef5e3dc4000000000000000000000000000000000000000000000000 closure -\nslot input i64\nslot input i64\n%0 = input 0\n%1 = input 1\n%2 = const i64 9223372036854775807\n%3 = const i64 -9223372036854775808\n%4 = i64.add %0 %2\n%5 = i64.mul %3 %4\n%6 = i64.sub %5 %1\nout %6\n";
        let graph = Graph::parse(wrapping.as_bytes()).unwrap();
        assert_eq!(graph.evaluate([1, 3]), 0u64.wrapping_sub(3));
        assert_eq!(graph.evaluate([0, 0]), 1 << 63);
    }

    #[test]
    fn every_line_outside_the_subset_refuses() {
        for (from, to, expected) in [
            (
                "ngraph-ir/0 ngraph-i64/0",
                "ngraph-ir/0 ngraph-f32/0",
                "header",
            ),
            ("closure -", "closure", "subject"),
            (
                "slot input i64\nslot input i64",
                "slot input i64\nslot param i64",
                "slot input",
            ),
            (
                "%2 = const i64 3",
                "%2 = const i64 03",
                "canonical signed decimal",
            ),
            (
                "%2 = const i64 3",
                "%2 = const i64 -0",
                "canonical signed decimal",
            ),
            (
                "%2 = const i64 3",
                "%2 = const i64 9223372036854775808",
                "i64 range",
            ),
            ("%4 = i64.add %2 %3", "%4 = i64.eq %2 %3", "i64.eq"),
            ("%4 = i64.add %2 %3", "%4 = i64.add %2 %4", "earlier node"),
            ("%4 = i64.add %2 %3", "%5 = i64.add %2 %3", "sequential"),
            ("%1 = input 1", "%1 = input 0", "repeats"),
            ("%1 = input 1", "%1 = input 2", "two-slot"),
            ("out %8\n", "out %9\n", "earlier node"),
            ("out %8\n", "", "no output"),
            ("out %8\n", "out %8\nout %8\n", "follows the output"),
            (
                "%8 = i64.add %7 %3\n",
                "%8 = i64.add %7 %3\nfact %3 integral input-validated\n",
                "outside the admitted subset",
            ),
        ] {
            let text = ORIGINAL.replacen(from, to, 1);
            assert_ne!(text, ORIGINAL, "{from}");
            let error = Graph::parse(text.as_bytes()).unwrap_err();
            assert!(error.contains(expected), "{from} -> {to}: {error}");
        }
        assert!(
            Graph::parse(ORIGINAL.trim_end().as_bytes())
                .unwrap_err()
                .contains("line feed")
        );
        assert!(Graph::parse(b"\xff\n").unwrap_err().contains("UTF-8"));
    }

    #[test]
    fn the_fold_replay_reconstructs_the_candidate() {
        let original = Graph::parse(ORIGINAL.as_bytes()).unwrap();
        let candidate = Graph::parse(rewritten().as_bytes()).unwrap();
        let replay = replay_certificate(
            &original,
            &candidate,
            certificate("0x0000000000000008").as_bytes(),
            &binding(),
        )
        .unwrap();
        assert_eq!(
            replay,
            Replay {
                steps: 1,
                folded_nodes: vec![4],
                rewired_nodes: Vec::new(),
            }
        );
        for input in [[0, 0], [7, 9], [u64::MAX, 1 << 63]] {
            assert_eq!(original.evaluate(input), candidate.evaluate(input));
        }
    }

    #[test]
    fn shared_xor_cancellation_rewires_and_prunes() {
        let original = "ngraph-ir/0 ngraph-i64/0\nsubject authored 3e9521c9ef5e3dc4000000000000000000000000000000000000000000000000 closure -\nslot input i64\nslot input i64\n%0 = input 0\n%1 = input 1\n%2 = i64.xor %1 %0\n%3 = i64.xor %0 %2\nout %3\n";
        let candidate = "ngraph-ir/0 ngraph-i64/0\nsubject authored 3e9521c9ef5e3dc4000000000000000000000000000000000000000000000000 closure -\nslot input i64\nslot input i64\n%0 = input 0\n%1 = input 1\nout %1\n";
        let original = Graph::parse(original.as_bytes()).unwrap();
        let candidate = Graph::parse(candidate.as_bytes()).unwrap();
        assert_eq!(original.evaluate([7, 9]), original.evaluate([0, 9]));
        assert_eq!(original.evaluate([7, 9]), 9);
        let witness = "{{\"schema\": \"ngraph-certificate-pair/v1\", \"revision\": \"ngraph-cert/3\", \"left\": \"{LEFT}\", \"right\": \"{RIGHT}\", \"prune\": true, \"steps\": [{{\"rule\": \"cancel-shared-xor\", \"node\": 3, \"operands\": [0, 2], \"aux\": 1, \"first_bits\": \"0x0000000000000000\", \"second_bits\": \"0x0000000000000000\", \"claimed\": \"0x0000000000000000\"}}]}}";
        let binding = Binding {
            revision: "ngraph-cert/3",
            left: LEFT,
            right: RIGHT,
        };
        assert_eq!(
            replay_certificate(&original, &candidate, witness.as_bytes(), &binding).unwrap(),
            Replay {
                steps: 1,
                folded_nodes: Vec::new(),
                rewired_nodes: vec![3],
            }
        );
        let swapped = witness.replace("\"operands\": [0, 2]", "\"operands\": [2, 0]");
        let error =
            replay_certificate(&original, &candidate, swapped.as_bytes(), &binding).unwrap_err();
        assert!(error.detail().contains("exclusive or"), "{error:?}");
        let no_prune = witness.replace("\"prune\": true", "\"prune\": false");
        let unpruned = "ngraph-ir/0 ngraph-i64/0\nsubject authored 3e9521c9ef5e3dc4000000000000000000000000000000000000000000000000 closure -\nslot input i64\nslot input i64\n%0 = input 0\n%1 = input 1\n%2 = i64.xor %1 %0\n%3 = i64.xor %0 %2\nout %1\n";
        let unpruned = Graph::parse(unpruned.as_bytes()).unwrap();
        assert!(replay_certificate(&original, &unpruned, no_prune.as_bytes(), &binding).is_ok());
    }

    #[test]
    fn the_empty_derivation_binds_identical_endpoints() {
        let graph = Graph::parse(ORIGINAL.as_bytes()).unwrap();
        let empty = format!(
            "{{\"schema\": \"ngraph-certificate-pair/v1\", \"revision\": \"ngraph-cert/0\", \"left\": \"{LEFT}\", \"right\": \"{LEFT}\", \"steps\": []}}"
        );
        let binding = Binding {
            revision: "ngraph-cert/0",
            left: LEFT,
            right: LEFT,
        };
        assert_eq!(
            replay_certificate(&graph, &graph, empty.as_bytes(), &binding).unwrap(),
            Replay {
                steps: 0,
                folded_nodes: Vec::new(),
                rewired_nodes: Vec::new(),
            }
        );
        let changed = Graph::parse(rewritten().as_bytes()).unwrap();
        let error = replay_certificate(&graph, &changed, empty.as_bytes(), &binding).unwrap_err();
        assert!(error.detail().contains("node 4"), "{error:?}");
    }

    #[test]
    fn substituted_and_malformed_certificates_refuse() {
        let original = Graph::parse(ORIGINAL.as_bytes()).unwrap();
        let candidate = Graph::parse(rewritten().as_bytes()).unwrap();
        let valid = certificate("0x0000000000000008");
        for (text, expected, unsupported) in [
            (certificate("0x0000000000000009"), "wrapping sum", false),
            (
                valid.replace("\"node\": 4", "\"node\": 5"),
                "addition",
                false,
            ),
            (
                valid.replace("\"operands\": [2, 3]", "\"operands\": [3, 2]"),
                "addition",
                false,
            ),
            (
                valid.replace(
                    "\"first_bits\": \"0x0000000000000003\"",
                    "\"first_bits\": \"0x0000000000000004\"",
                ),
                "records",
                false,
            ),
            (valid.replace(LEFT, RIGHT), "left endpoint", false),
            (
                valid.replace("ngraph-cert/0", "ngraph-cert/2"),
                "revision",
                true,
            ),
            (
                valid.replace("fold-add-constants", "neutral-add-left"),
                "admits",
                true,
            ),
            (
                valid.replace("ngraph-certificate-pair/v1", "ngraph-certificate-pair/v2"),
                "schema",
                true,
            ),
            (
                valid.replace("\"steps\": [", "\"steps\": [[["),
                "malformed",
                false,
            ),
            (
                valid.replace("\"claimed\"", "\"extra\": 1, \"claimed\""),
                "malformed",
                false,
            ),
            (valid.replace("0x0000000000000008", "0x8"), "sixteen", false),
        ] {
            let error =
                replay_certificate(&original, &candidate, text.as_bytes(), &binding()).unwrap_err();
            assert!(error.detail().contains(expected), "{text}: {error:?}");
            assert_eq!(
                matches!(error, Refusal::Unsupported(_)),
                unsupported,
                "{text}: {error:?}"
            );
        }
        let changed = Graph::parse(rewritten().replace("out %8", "out %7").as_bytes()).unwrap();
        let error =
            replay_certificate(&original, &changed, valid.as_bytes(), &binding()).unwrap_err();
        assert!(error.detail().contains("the output"), "{error:?}");
    }

    #[test]
    fn words_keep_exact_transport_form() {
        assert_eq!(word(8), "0x0000000000000008");
        assert_eq!(hex_word("0xFFFFFFFFFFFFFFFF").unwrap(), u64::MAX);
        assert!(hex_word("0xFFFFFFFFFFFFFFFFF").is_err());
        assert!(hex_word("8").is_err());
    }
}
