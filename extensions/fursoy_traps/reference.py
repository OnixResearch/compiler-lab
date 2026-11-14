"""Define the finite RV64 trap contract without candidate RTL.

The retained privileged specification uses revision
5f1104a0613af80219232b1e4bc108f9ec2bd6b2. The corpus records source
anchors, the initial state, the supported inputs, and finite limits.
Optional double-trap, hypervisor, and interrupt extensions are absent.
This contract selects zero TVAL for illegal instructions and EBREAK.
"""

MASK64 = (1 << 64) - 1
INTERRUPT = 1 << 63
XLEN_STATUS = 0x0000000A00000000
SIE = 1 << 1
MIE = 1 << 3
SPIE = 1 << 5
MPIE = 1 << 7
SPP = 1 << 8
MPP = 3 << 11
STATUS_MASK = SIE | MIE | SPIE | MPIE | SPP | MPP
EXCEPTION_DELEGATION = (1 << 2) | (1 << 3) | (1 << 8) | (1 << 9)
INTERRUPT_INPUTS = (1 << 3) | (1 << 7) | (1 << 9) | (1 << 11)
WORD_FIELDS = (
    "pc", "tval", "mtvec", "stvec", "mstatus", "medeleg", "mideleg", "mie", "pending"
)


def _word(value):
    return f"{value & MASK64:016x}"


def expected(case):
    """Return exact before and after fields for one supported event.

    Word fields contain sixteen lowercase hexadecimal digits without 0x.
    Bit fields and privilege use decimal integers. An absent target field
    means that redirect is zero and target data has no contract value.
    These finite expectations do not establish whole-core correctness.
    """
    words = {name: int(case[name], 16) for name in WORD_FIELDS}
    if any(value < 0 or value > MASK64 for value in words.values()):
        raise ValueError("Case words must fit unsigned RV64 values")
    origin = case["origin_priv"]
    kind = case["kind"]
    cause = case["cause"]
    status = words["mstatus"]
    if origin not in (0, 1, 3):
        raise ValueError("The origin privilege must be U, S, or M")
    if kind not in ("exception", "interrupt"):
        raise ValueError("The event must be an exception or interrupt")
    if words["pc"] == 0 or words["pc"] & 3:
        raise ValueError("The event PC must be nonzero and four-byte aligned")
    if any(words[name] & 3 not in (0, 1) for name in ("mtvec", "stvec")):
        raise ValueError("Trap vectors must use direct or vectored mode")
    if status & ~STATUS_MASK != XLEN_STATUS or (status & MPP) >> 11 == 2:
        raise ValueError("MSTATUS must use fixed RV64 widths and legal status bits")
    if origin != 3 and (not status & MPIE or status & MPP):
        raise ValueError("S and U prestate must have MPIE=1 and MPP=0 after MRET")
    if words["medeleg"] & ~EXCEPTION_DELEGATION:
        raise ValueError("MEDELEG exceeds the declared exception inputs")
    if words["mideleg"] & ~(1 << 9) or words["mie"] & ~INTERRUPT_INPUTS:
        raise ValueError("Interrupt controls exceed the declared inputs")
    if words["tval"] != 0:
        raise ValueError("This finite contract selects zero TVAL")

    # machine.adoc: mstatus_xpie_xie_xpp_trap_op and intr_mip_mie_op.
    # supervisor.adoc: sie_sip_supervisor_strap.
    if kind == "exception":
        if cause not in (2, 3, {0: 8, 1: 9, 3: 11}[origin]):
            raise ValueError("Exception cause does not match the declared origin")
        if words["pending"]:
            raise ValueError("Exception cases must not assert interrupt pins")
        target_priv = 1 if origin != 3 and words["medeleg"] & (1 << cause) else 3
        accepted = True
    else:
        if cause not in (3, 7, 9, 11) or words["pending"] != 1 << cause:
            raise ValueError("Interrupt cases must assert one declared cause bit")
        target_priv = 1 if words["mideleg"] & (1 << cause) else 3
        global_bit = SIE if target_priv == 1 else MIE
        enabled = origin < target_priv or (origin == target_priv and status & global_bit)
        accepted = bool(words["mie"] & words["pending"] and enabled)

    before = {
        "priv": origin,
        "mstatus": _word(status),
        "redirect": 0,
        "flush": 0,
        "mepc": _word(0x11110000),
        "mcause": _word(0x1234),
        "mtval": _word(0),
        "sepc": _word(0x22220000),
        "scause": _word(0x5678),
        "stval": _word(0),
        "mtvec": _word(words["mtvec"]),
        "stvec": _word(words["stvec"]),
        "mie": _word(words["mie"]),
        "mideleg": _word(words["mideleg"]),
        "illegal": 0,
        "pending": 0,
    }
    after = dict(before)
    if kind == "exception":
        after.update(decode_exception=1, decode_cause=cause)
    if accepted:
        # machine.adoc: trap_del_s_mode_op, trap_del_s_mode_no_m_mode.
        # Both trap banks preserve all state in the other bank.
        if target_priv == 3:
            status = (status & ~(MIE | MPIE | MPP)) | (origin << 11)
            status |= MPIE if words["mstatus"] & MIE else 0
            bank = "m"
        else:
            status = (status & ~(SIE | SPIE | SPP)) | (origin << 8)
            status |= SPIE if words["mstatus"] & SIE else 0
            bank = "s"
        vector = words[f"{bank}tvec"]
        # mtvec_mode_vectored_op and supervisor.adoc stvec_mode_enc.
        offset = 4 * cause if kind == "interrupt" and vector & 3 == 1 else 0
        after.update(
            priv=target_priv,
            mstatus=_word(status),
            redirect=1,
            flush=1,
            target=_word((vector & ~3) + offset),
        )
        after[f"{bank}epc"] = _word(words["pc"])
        after[f"{bank}cause"] = _word(cause | (INTERRUPT if kind == "interrupt" else 0))
        after[f"{bank}tval"] = _word(words["tval"])
    return {"before": before, "after": after}
