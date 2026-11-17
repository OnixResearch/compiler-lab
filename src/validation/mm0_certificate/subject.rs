//! Exact Noble subject bytes and the claim that this profile reconstructs from them.
//!
//! The decoder reads only the canonical `ngraph-ir/0 ngraph-i64/0` printer form with input
//! slots, `const`, `input`, `i64.add`, and `i64.mul` nodes, and ordered outputs.
//! The certificate decoder reads `ngraph-cert/0 ngraph-sem/0` envelopes with
//! `FoldAddConstants` steps only. Every other form is unsupported here.

use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;

pub(super) const REPRESENTATION: &str = "ngraph-ir/0 ngraph-i64/0";
pub(super) const CERTIFICATE: &str = "ngraph-cert/0 ngraph-sem/0";
const SUBJECT_KINDS: [&str; 4] = ["authored", "authored-nickel", "extracted", "captured"];
/// The largest subject file that this profile reads.
pub(super) const MAX_SUBJECT_BYTES: usize = 1 << 20;
const MAX_NODES: usize = 4096;
const MAX_SLOTS: usize = 16;
const MAX_OUTPUTS: usize = 256;
/// Bound on the expanded output terms, because shared nodes unfold into trees.
const MAX_MODEL_NODES: usize = 1 << 16;
/// The certificate step bound of `ngraph-cert/0`.
const MAX_STEPS: usize = 64;
const MODULUS: u128 = 1 << 64;

/// One decoding failure. `unsupported` marks a valid form outside this profile.
#[derive(Debug)]
pub(super) struct DecodeError {
    pub unsupported: bool,
    pub detail: String,
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for DecodeError {}

fn unsupported(detail: impl Into<String>) -> anyhow::Error {
    DecodeError {
        unsupported: true,
        detail: detail.into(),
    }
    .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Node {
    Input(usize),
    Constant(u64),
    Add(usize, usize),
    Mul(usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Graph {
    /// The subject line after `subject `.
    pub subject: String,
    pub slots: usize,
    pub nodes: Vec<Node>,
    pub outputs: Vec<usize>,
}

fn decimal_index(text: &str) -> Option<usize> {
    if text.is_empty() || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn node_reference(text: &str, before: usize) -> Result<usize> {
    let index = text
        .strip_prefix('%')
        .and_then(decimal_index)
        .with_context(|| format!("The node reference {text} is not canonical"))?;
    ensure!(
        index < before,
        "The node reference {text} does not name an earlier node"
    );
    Ok(index)
}

/// Decode the canonical printer form of one pure I64 graph.
pub(super) fn graph(bytes: &[u8]) -> Result<Graph> {
    ensure!(
        bytes.len() <= MAX_SUBJECT_BYTES,
        "The graph exceeds {MAX_SUBJECT_BYTES} bytes"
    );
    let text = std::str::from_utf8(bytes).context("The graph is not UTF-8")?;
    ensure!(text.ends_with('\n'), "The graph lacks its final newline");
    let lines: Vec<&str> = text[..text.len() - 1].split('\n').collect();
    ensure!(lines.len() >= 3, "The graph is too short");
    if lines[0] != REPRESENTATION {
        if lines[0].starts_with("ngraph-ir/0 ") {
            return Err(unsupported(format!(
                "The graph profile {} is outside {REPRESENTATION}",
                lines[0]
            )));
        }
        bail!("The graph header is not {REPRESENTATION}");
    }
    let subject = lines[1]
        .strip_prefix("subject ")
        .context("The second graph line is not the subject line")?;
    let fields: Vec<&str> = subject.split(' ').collect();
    ensure!(
        fields.len() == 4
            && SUBJECT_KINDS.contains(&fields[0])
            && fields[1].len() == 64
            && fields[1]
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && fields[2] == "closure"
            && (fields[3] == "-"
                || fields[3]
                    .split(',')
                    .all(|item| decimal_index(item).is_some())),
        "The subject line is not canonical"
    );
    let mut index = 2;
    let mut slots = 0;
    while let Some(line) = lines.get(index)
        && line.starts_with("slot ")
    {
        if *line != "slot input i64" {
            return Err(unsupported(format!(
                "The slot {line} is outside the input-only I64 profile"
            )));
        }
        slots += 1;
        ensure!(slots <= MAX_SLOTS, "The graph declares too many slots");
        index += 1;
    }
    if let Some(line) = lines.get(index)
        && (line.starts_with("shape ")
            || line.starts_with("fact ")
            || line.starts_with("literal-modes "))
    {
        return Err(unsupported(format!(
            "The graph record {line} is outside this profile"
        )));
    }
    let mut nodes = Vec::new();
    while let Some(line) = lines.get(index)
        && line.starts_with('%')
    {
        ensure!(nodes.len() < MAX_NODES, "The graph has too many nodes");
        let (head, body) = line
            .split_once(" = ")
            .with_context(|| format!("The node line {line} is not canonical"))?;
        ensure!(
            head == format!("%{}", nodes.len()),
            "The node {head} is out of sequence"
        );
        let words: Vec<&str> = body.split(' ').collect();
        let node = match words.as_slice() {
            ["input", slot] => {
                let slot = decimal_index(slot).context("The input slot is not canonical")?;
                ensure!(slot < slots, "The input names an undeclared slot {slot}");
                Node::Input(slot)
            }
            ["const", "i64", value] => {
                let parsed: i64 = value
                    .parse()
                    .with_context(|| format!("The constant {value} is not an I64"))?;
                ensure!(
                    parsed.to_string() == *value,
                    "The constant {value} is not canonical"
                );
                Node::Constant(parsed as u64)
            }
            ["i64.add", left, right] => Node::Add(
                node_reference(left, nodes.len())?,
                node_reference(right, nodes.len())?,
            ),
            ["i64.mul", left, right] => Node::Mul(
                node_reference(left, nodes.len())?,
                node_reference(right, nodes.len())?,
            ),
            [operation, ..] => {
                return Err(unsupported(format!(
                    "The operation {operation} is outside this profile"
                )));
            }
            [] => bail!("The node line {line} is empty"),
        };
        nodes.push(node);
        index += 1;
    }
    let mut outputs = Vec::new();
    while let Some(line) = lines.get(index) {
        if line.starts_with("fact ") {
            return Err(unsupported(format!(
                "The graph record {line} is outside this profile"
            )));
        }
        let reference = line
            .strip_prefix("out ")
            .with_context(|| format!("Unexpected graph line {line}"))?;
        outputs.push(node_reference(reference, nodes.len())?);
        ensure!(
            outputs.len() <= MAX_OUTPUTS,
            "The graph has too many outputs"
        );
        index += 1;
    }
    ensure!(!outputs.is_empty(), "The graph has no output");
    let graph = Graph {
        subject: subject.to_owned(),
        slots,
        nodes,
        outputs,
    };
    ensure!(
        render(&graph).as_bytes() == bytes,
        "The graph is not in canonical printer form"
    );
    Ok(graph)
}

/// The canonical printer form of a graph.
pub(super) fn render(graph: &Graph) -> String {
    let mut text = format!("{REPRESENTATION}\nsubject {}\n", graph.subject);
    for _ in 0..graph.slots {
        text.push_str("slot input i64\n");
    }
    for (index, node) in graph.nodes.iter().enumerate() {
        let body = match node {
            Node::Input(slot) => format!("input {slot}"),
            Node::Constant(bits) => format!("const i64 {}", *bits as i64),
            Node::Add(left, right) => format!("i64.add %{left} %{right}"),
            Node::Mul(left, right) => format!("i64.mul %{left} %{right}"),
        };
        text.push_str(&format!("%{index} = {body}\n"));
    }
    for output in &graph.outputs {
        text.push_str(&format!("out %{output}\n"));
    }
    text
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(super) struct Step {
    pub node: usize,
    pub operands: [usize; 2],
    pub first_bits: u64,
    pub second_bits: u64,
    pub claimed: u64,
}

fn decimal_u64(text: &str) -> Result<u64> {
    ensure!(
        !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()),
        "The certificate token {text} is not decimal"
    );
    text.parse()
        .with_context(|| format!("The certificate token {text} exceeds 64 bits"))
}

/// Decode an `ngraph-cert/0` envelope with exactly the producer token form.
pub(super) fn certificate(bytes: &[u8]) -> Result<Vec<Step>> {
    ensure!(
        bytes.len() <= MAX_SUBJECT_BYTES,
        "The certificate exceeds {MAX_SUBJECT_BYTES} bytes"
    );
    let text = std::str::from_utf8(bytes).context("The certificate is not UTF-8")?;
    let tokens: Vec<&str> = text.split(' ').collect();
    ensure!(tokens.len() >= 3, "The certificate envelope is too short");
    if tokens[0] != "ngraph-cert/0" || tokens[1] != "ngraph-sem/0" {
        if tokens[0].starts_with("ngraph-cert/") {
            return Err(unsupported(format!(
                "The certificate {} {} is outside {CERTIFICATE}",
                tokens[0], tokens[1]
            )));
        }
        bail!("The certificate header is not {CERTIFICATE}");
    }
    let count = decimal_u64(tokens[2])?;
    ensure!(
        count >= 1 && count <= MAX_STEPS as u64,
        "The certificate declares {count} steps, outside 1 through {MAX_STEPS}"
    );
    ensure!(
        tokens.len() == 3 + 7 * count as usize,
        "The certificate token count differs from its declared steps"
    );
    let mut steps = Vec::new();
    for chunk in tokens[3..].chunks(7) {
        let values = chunk
            .iter()
            .map(|token| decimal_u64(token))
            .collect::<Result<Vec<u64>>>()?;
        if values[0] != 0 {
            return Err(unsupported(format!(
                "The certificate rule {} is not FoldAddConstants",
                values[0]
            )));
        }
        let index = |value: u64| usize::try_from(value).context("A certificate node is too large");
        steps.push(Step {
            node: index(values[1])?,
            operands: [index(values[2])?, index(values[3])?],
            first_bits: values[4],
            second_bits: values[5],
            claimed: values[6],
        });
    }
    ensure!(
        steps.windows(2).all(|pair| pair[0].node < pair[1].node),
        "The certificate steps are not in strictly increasing node order"
    );
    Ok(steps)
}

/// Replay every fold on the original graph and require the exact rewritten graph.
pub(super) fn replay(before: &Graph, after: &Graph, steps: &[Step]) -> Result<()> {
    let mut expected = before.clone();
    for step in steps {
        let node = before
            .nodes
            .get(step.node)
            .with_context(|| format!("The fold names absent node %{}", step.node))?;
        ensure!(
            *node == Node::Add(step.operands[0], step.operands[1]),
            "The folded node %{} is not i64.add %{} %{}",
            step.node,
            step.operands[0],
            step.operands[1]
        );
        for (operand, bits) in step
            .operands
            .iter()
            .zip([step.first_bits, step.second_bits])
        {
            ensure!(
                before.nodes[*operand] == Node::Constant(bits),
                "The fold operand %{operand} does not hold the certified bits {bits}"
            );
        }
        ensure!(
            step.first_bits.wrapping_add(step.second_bits) == step.claimed,
            "The certified value {} is not the 64-bit wrapping sum",
            step.claimed
        );
        expected.nodes[step.node] = Node::Constant(step.claimed);
    }
    ensure!(
        expected == *after,
        "The rewritten graph is not the original graph with the certified folds"
    );
    Ok(())
}

/// One output term of the arithmetic interpretation: naturals modulo 2^64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Model {
    Input(usize),
    Constant(u128),
    Add(Box<Model>, Box<Model>),
    Mul(Box<Model>, Box<Model>),
}

impl Model {
    pub(super) fn describe(&self) -> String {
        match self {
            Self::Input(slot) => format!("input{slot}"),
            Self::Constant(value) => value.to_string(),
            Self::Add(left, right) => format!("(add {} {})", left.describe(), right.describe()),
            Self::Mul(left, right) => format!("(mul {} {})", left.describe(), right.describe()),
        }
    }
}

/// The ordered output terms. Shared nodes unfold into trees under a size bound.
pub(super) fn outputs(graph: &Graph) -> Result<Vec<Model>> {
    let mut budget = MAX_MODEL_NODES;
    let mut cache: BTreeMap<usize, Model> = BTreeMap::new();
    graph
        .outputs
        .iter()
        .map(|output| unfold(graph, *output, &mut cache, &mut budget))
        .collect()
}

fn unfold(
    graph: &Graph,
    index: usize,
    cache: &mut BTreeMap<usize, Model>,
    budget: &mut usize,
) -> Result<Model> {
    if let Some(model) = cache.get(&index) {
        let size = size(model);
        if *budget < size {
            return Err(unsupported(
                "The unfolded output terms exceed the size bound",
            ));
        }
        *budget -= size;
        return Ok(model.clone());
    }
    if *budget == 0 {
        return Err(unsupported(
            "The unfolded output terms exceed the size bound",
        ));
    }
    *budget -= 1;
    let model = match graph.nodes[index] {
        Node::Input(slot) => Model::Input(slot),
        Node::Constant(bits) => Model::Constant(u128::from(bits)),
        Node::Add(left, right) => Model::Add(
            Box::new(unfold(graph, left, cache, budget)?),
            Box::new(unfold(graph, right, cache, budget)?),
        ),
        Node::Mul(left, right) => Model::Mul(
            Box::new(unfold(graph, left, cache, budget)?),
            Box::new(unfold(graph, right, cache, budget)?),
        ),
    };
    cache.insert(index, model.clone());
    Ok(model)
}

fn size(model: &Model) -> usize {
    match model {
        Model::Input(_) | Model::Constant(_) => 1,
        Model::Add(left, right) | Model::Mul(left, right) => 1 + size(left) + size(right),
    }
}

/// Every constant must be the canonical residue of its I64 bits.
pub(super) fn canonical_constants(model: &Model) -> bool {
    match model {
        Model::Input(_) => true,
        Model::Constant(value) => *value < MODULUS,
        Model::Add(left, right) | Model::Mul(left, right) => {
            canonical_constants(left) && canonical_constants(right)
        }
    }
}

/// Mutations of retained subjects for required controls.
pub(super) mod mutate {
    use super::{Graph, Node, Step, outputs};

    /// Swap the first two outputs that hold different terms.
    pub(in crate::validation::mm0_certificate) fn reorder_outputs(graph: &Graph) -> Option<Graph> {
        let models = outputs(graph).ok()?;
        for first in 0..graph.outputs.len() {
            for second in first + 1..graph.outputs.len() {
                if models[first] != models[second] {
                    let mut changed = graph.clone();
                    changed.outputs.swap(first, second);
                    return Some(changed);
                }
            }
        }
        None
    }

    /// Replace one operand of a binary node so that some output term changes.
    ///
    /// `consumer_of` restricts the change to operands that name that node.
    pub(in crate::validation::mm0_certificate) fn redirect_operand(
        graph: &Graph,
        consumer_of: Option<usize>,
    ) -> Option<Graph> {
        let original = outputs(graph).ok()?;
        for (index, node) in graph.nodes.iter().enumerate() {
            let operands = match node {
                Node::Add(left, right) | Node::Mul(left, right) => [*left, *right],
                _ => continue,
            };
            for position in [1, 0] {
                if consumer_of.is_some_and(|target| operands[position] != target) {
                    continue;
                }
                for replacement in 0..index {
                    if replacement == operands[position] {
                        continue;
                    }
                    let mut changed = graph.clone();
                    let mut updated = operands;
                    updated[position] = replacement;
                    changed.nodes[index] = match node {
                        Node::Add(..) => Node::Add(updated[0], updated[1]),
                        _ => Node::Mul(updated[0], updated[1]),
                    };
                    if outputs(&changed).ok()? != original {
                        return Some(changed);
                    }
                }
            }
        }
        None
    }

    /// Change the first certified operand constant of the first fold step.
    pub(in crate::validation::mm0_certificate) fn consumed_bits(
        graph: &Graph,
        steps: &[Step],
    ) -> Option<Graph> {
        let step = steps.first()?;
        let operand = step.operands[0];
        let Node::Constant(bits) = graph.nodes.get(operand)? else {
            return None;
        };
        let mut changed = graph.clone();
        changed.nodes[operand] = Node::Constant(bits.wrapping_add(1));
        Some(changed)
    }

    /// Change the first subject identity digit while keeping the graph meaning.
    pub(in crate::validation::mm0_certificate) fn stale_subject(graph: &Graph) -> Option<Graph> {
        let mut fields: Vec<String> = graph.subject.split(' ').map(str::to_owned).collect();
        let identity = fields.get_mut(1)?;
        let first = identity.chars().next()?;
        let replacement = if first == '0' { '1' } else { '0' };
        identity.replace_range(0..1, &replacement.to_string());
        let mut changed = graph.clone();
        changed.subject = fields.join(" ");
        Some(changed)
    }
}
