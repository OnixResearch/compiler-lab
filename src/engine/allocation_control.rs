//! A checker-level control for symbolic register dataflow.
//!
//! This fixture does not qualify register pressure or final machine code.

use anyhow::{Context, Result, ensure};
use regalloc2::checker::{Checker, CheckerError};
use regalloc2::{
    Block, Function, Inst, InstRange, MachineEnv, Operand, Output, PReg, PRegSet, RegClass,
    RegallocOptions, VReg,
};
use serde::{Deserialize, Serialize};

/// The complete result of the positive and negative controls.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlReport {
    pub schema: u32,
    pub allocator: String,
    pub passed: bool,
    pub fixture: FixtureEvidence,
    /// Complete Debug representation of the pinned MachineEnv.
    pub machine_environment: String,
    pub original_output: OutputEvidence,
    pub damaged_output: Option<OutputEvidence>,
    pub change: Option<AllocationChange>,
    pub positive: CheckerOutcome,
    pub damaged: CheckerOutcome,
    /// The pinned wrapper exposes Debug, but no public error-list accessor.
    pub diagnostic_limit: String,
}

/// A single-block SSA fixture with two distinct integer definitions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FixtureEvidence {
    pub entry_block: usize,
    /// Half-open instruction range for the only block.
    pub block_instruction_range: [usize; 2],
    pub successors: Vec<usize>,
    pub predecessors: Vec<usize>,
    pub block_parameters: Vec<usize>,
    pub virtual_register_count: usize,
    pub spillslot_size: usize,
    pub instructions: Vec<InstructionEvidence>,
}

/// Operand bits preserve the complete pinned regalloc2 operand encoding.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstructionEvidence {
    pub index: usize,
    pub opcode: String,
    pub operand_bits: Vec<u64>,
    pub operands: Vec<String>,
    pub clobbers: Vec<usize>,
    pub is_return: bool,
    pub is_branch: bool,
}

/// Full allocator output, plus direct access to its allocation layout.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputEvidence {
    pub num_spillslots: usize,
    pub allocations: Vec<String>,
    pub instruction_allocation_offsets: Vec<u32>,
    /// This includes edits, debug locations, and allocator statistics.
    pub raw_debug: String,
}

impl From<&Output> for OutputEvidence {
    fn from(output: &Output) -> Self {
        Self {
            num_spillslots: output.num_spillslots,
            allocations: output
                .allocs
                .iter()
                .map(|alloc| format!("{alloc:?}"))
                .collect(),
            instruction_allocation_offsets: output.inst_alloc_offsets.clone(),
            raw_debug: format!("{output:?}"),
        }
    }
}

/// Exactly one allocation changes. Instruction and operand indices stay valid.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AllocationChange {
    pub instruction: usize,
    pub operand: usize,
    pub allocation_index: usize,
    pub original_allocation: String,
    pub damaged_allocation: String,
    pub expected_virtual_register: usize,
    pub actual_virtual_register: usize,
    pub expected_error_variant: String,
    pub expected_diagnostic: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CheckerOutcome {
    Pass,
    Rejected {
        intended_defect: bool,
        /// Complete, unchanged Debug representation of CheckerErrors.
        diagnostic: String,
    },
    NotReached,
}

#[derive(Debug)]
struct Fixture {
    instructions: [Vec<Operand>; 3],
}

impl Fixture {
    fn new() -> Self {
        let first = VReg::new(0, RegClass::Int);
        let second = VReg::new(1, RegClass::Int);
        Self {
            instructions: [
                vec![Operand::reg_def(first)],
                vec![Operand::reg_def(second)],
                vec![Operand::reg_use(first), Operand::reg_use(second)],
            ],
        }
    }

    fn evidence(&self) -> FixtureEvidence {
        FixtureEvidence {
            entry_block: 0,
            block_instruction_range: [0, self.num_insts()],
            successors: vec![],
            predecessors: vec![],
            block_parameters: vec![],
            virtual_register_count: self.num_vregs(),
            spillslot_size: 1,
            instructions: self
                .instructions
                .iter()
                .enumerate()
                .map(|(index, operands)| InstructionEvidence {
                    index,
                    opcode: if index == 2 { "return" } else { "define" }.to_owned(),
                    operand_bits: operands.iter().map(|op| op.bits()).collect(),
                    operands: operands.iter().map(|op| format!("{op:?}")).collect(),
                    clobbers: vec![],
                    is_return: index == 2,
                    is_branch: false,
                })
                .collect(),
        }
    }
}

impl Function for Fixture {
    fn num_insts(&self) -> usize {
        self.instructions.len()
    }
    fn num_blocks(&self) -> usize {
        1
    }
    fn entry_block(&self) -> Block {
        Block::new(0)
    }
    fn block_insns(&self, _block: Block) -> InstRange {
        InstRange::new(Inst::new(0), Inst::new(self.num_insts()))
    }
    fn block_succs(&self, _block: Block) -> &[Block] {
        &[]
    }
    fn block_preds(&self, _block: Block) -> &[Block] {
        &[]
    }
    fn block_params(&self, _block: Block) -> &[VReg] {
        &[]
    }
    fn is_ret(&self, insn: Inst) -> bool {
        insn.index() == 2
    }
    fn is_branch(&self, _insn: Inst) -> bool {
        false
    }
    fn branch_blockparams(&self, _block: Block, _insn: Inst, _succ_idx: usize) -> &[VReg] {
        &[]
    }
    fn inst_operands(&self, insn: Inst) -> &[Operand] {
        &self.instructions[insn.index()]
    }
    fn inst_clobbers(&self, _insn: Inst) -> PRegSet {
        PRegSet::empty()
    }
    fn num_vregs(&self) -> usize {
        2
    }
    fn spillslot_size(&self, _regclass: RegClass) -> usize {
        1
    }
}

fn check(fixture: &Fixture, environment: &MachineEnv, output: &Output) -> CheckerOutcome {
    let mut checker = Checker::new(fixture, environment);
    checker.prepare(output);
    match checker.run() {
        Ok(()) => CheckerOutcome::Pass,
        Err(error) => CheckerOutcome::Rejected {
            intended_defect: false,
            diagnostic: format!("{error:?}"),
        },
    }
}

/// Allocate valid SSA, check it, then change one use to the other live value.
///
/// Allocation errors return Err. Panics propagate and cannot satisfy this control.
/// Only the exact expected symbolic-value error can set `passed` to true.
pub fn run() -> Result<ControlReport> {
    let fixture = Fixture::new();
    let environment = MachineEnv {
        preferred_regs_by_class: [
            [PReg::new(0, RegClass::Int), PReg::new(1, RegClass::Int)]
                .into_iter()
                .collect(),
            PRegSet::empty(),
            PRegSet::empty(),
        ],
        non_preferred_regs_by_class: [PRegSet::empty(); 3],
        scratch_by_class: [Some(PReg::new(2, RegClass::Int)), None, None],
        fixed_stack_slots: vec![],
    };
    let options = RegallocOptions {
        validate_ssa: true,
        ..RegallocOptions::default()
    };
    let original = regalloc2::run(&fixture, &environment, &options)
        .context("allocation control: valid SSA allocation failed")?;
    let positive = check(&fixture, &environment, &original);
    let mut report = ControlReport {
        schema: 1,
        allocator: "regalloc2 0.15.2, Ion, validate_ssa=true".to_owned(),
        passed: false,
        fixture: fixture.evidence(),
        machine_environment: format!("{environment:?}"),
        original_output: OutputEvidence::from(&original),
        damaged_output: None,
        change: None,
        positive,
        damaged: CheckerOutcome::NotReached,
        diagnostic_limit: "CheckerErrors has a private error list and only Debug diagnostics. Acceptance requires the complete expected single-error diagnostic.".to_owned(),
    };
    if !matches!(report.positive, CheckerOutcome::Pass) {
        return Ok(report);
    }

    let instruction = Inst::new(2);
    let allocations = original.inst_allocs(instruction);
    ensure!(
        allocations.len() == 2,
        "allocation control: invalid return allocation shape"
    );
    let first = allocations[0];
    let second = allocations[1];
    ensure!(
        first.is_reg() && second.is_reg() && first != second,
        "allocation control: expected two distinct live integer registers"
    );
    let allocation_index = original.inst_alloc_offsets[instruction.index()] as usize;
    let mut damaged = original.clone();
    damaged.allocs[allocation_index] = second;

    // CheckerErrors has no public iterator. Build the public error variant and
    // compare the whole wrapper. A different error or extra error cannot pass.
    let expected_error = CheckerError::IncorrectValuesInAllocation {
        inst: instruction,
        op: fixture.inst_operands(instruction)[0],
        alloc: second,
        actual: [VReg::new(1, RegClass::Int)].into_iter().collect(),
    };
    let expected_diagnostic = format!("CheckerErrors {{ errors: [{expected_error:?}] }}");
    let mut outcome = check(&fixture, &environment, &damaged);
    if let CheckerOutcome::Rejected {
        intended_defect,
        diagnostic,
    } = &mut outcome
    {
        *intended_defect = *diagnostic == expected_diagnostic;
        report.passed = *intended_defect;
    }
    report.change = Some(AllocationChange {
        instruction: instruction.index(),
        operand: 0,
        allocation_index,
        original_allocation: format!("{first:?}"),
        damaged_allocation: format!("{second:?}"),
        expected_virtual_register: 0,
        actual_virtual_register: 1,
        expected_error_variant: "IncorrectValuesInAllocation".to_owned(),
        expected_diagnostic,
    });
    report.damaged_output = Some(OutputEvidence::from(&damaged));
    report.damaged = outcome;
    Ok(report)
}
