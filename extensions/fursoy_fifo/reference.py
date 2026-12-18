"""Define FIFO traces with an independent item queue."""

COVER_IDS = (
    "assumptions-satisfiable",
    "full-state",
    "empty-after-drain",
    "simultaneous-push-pop",
    "full-replacement-reachable",
    "wraparound",
    "repeated-stalls",
    "reset-nonempty",
    "flush-nonempty",
)


def expected(case):
    """Return the observable trace, transfer totals, pending items, and covers."""
    capacity = case["capacity"]
    queue = []
    trace = []
    reached = set()
    accepted = delivered = discarded = 0
    epoch_accepted = epoch_delivered = 0
    previous_stall = False

    def record(cycle, phase, suppressed, ready):
        valid = bool(queue) and not suppressed
        trace.append({
            "cycle": cycle,
            "phase": phase,
            "in_ready": int(not suppressed and (len(queue) < capacity or ready)),
            "out_valid": int(valid),
            "out_data": f"{queue[0] if valid else 0:02x}",
        })

    for index, cycle in enumerate(case["cycles"]):
        rst = bool(cycle["rst"])
        flush = bool(cycle["flush"])
        suppressed = rst or flush
        ready = bool(cycle["out_ready"])
        valid = bool(cycle["in_valid"])
        data = int(cycle["in_data"], 16)
        record(index, "before", suppressed, ready)
        reached.add("assumptions-satisfiable")
        if rst and queue:
            reached.add("reset-nonempty")
        if flush and not rst and queue:
            reached.add("flush-nonempty")
        if suppressed:
            discarded += len(queue)
            queue.clear()
            epoch_accepted = epoch_delivered = 0
            previous_stall = False
        else:
            pop = bool(queue) and ready
            push = valid and (len(queue) < capacity or ready)
            stall = bool(queue) and not ready
            if len(queue) == capacity:
                reached.add("full-state")
            if not queue and epoch_delivered:
                reached.add("empty-after-drain")
            if push and pop:
                reached.add("simultaneous-push-pop")
                if len(queue) == capacity:
                    reached.add("full-replacement-reachable")
            if epoch_accepted > 2 * capacity and epoch_delivered >= capacity:
                reached.add("wraparound")
            if stall and previous_stall:
                reached.add("repeated-stalls")
            previous_stall = stall
            if pop:
                queue.pop(0)
                delivered += 1
                epoch_delivered += 1
            if push:
                queue.append(data)
                accepted += 1
                epoch_accepted += 1
        record(index, "after", suppressed, ready)

    return {
        "trace": trace,
        "accepted": accepted,
        "delivered": delivered,
        "discarded": discarded,
        "pending": [f"0x{word:02x}" for word in queue],
        "covers": [identity for identity in COVER_IDS if identity in reached],
    }
