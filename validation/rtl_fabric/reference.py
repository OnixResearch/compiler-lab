"""An independent finite transition model for the fabric.

The model mirrors one synchronous clock and one arbiter commit per cycle.
It consumes the recorded input columns and produces the expected state.
"""


def initial():
    return {"a": (0, 0), "b": (0, 0), "t": (0, 0), "c": (0, 0),
            "d": (0, 0), "s": (0, 0), "out": (0, 0)}


def reset(state):
    """The reset clears the occupancy bits and keeps the stale values."""
    cleared = dict(state)
    for name in ("a", "b", "t", "c", "d", "s", "out"):
        cleared[name] = (0, state[name][1])
    return cleared


def step(state, x_in, x_valid, y_in, y_valid, rst):
    if rst:
        return reset(state)
    a_have, a_val = state["a"]
    b_have, b_val = state["b"]
    t_have, t_val = state["t"]
    c_have, c_val = state["c"]
    d_have, d_val = state["d"]
    s_have, s_val = state["s"]
    nxt = {key: value for key, value in state.items()}
    nxt["out"] = (0, state["out"][1])  # out_valid clears each cycle
    if not a_have and x_valid:
        nxt["a"] = (1, x_in)
    elif not b_have and y_valid:
        nxt["b"] = (1, y_in)
    elif a_have and b_have and not t_have:
        nxt["t"] = (1, 1 - (a_val & b_val))
    elif t_have and not c_have and not d_have:
        nxt["c"] = (1, t_val)
        nxt["d"] = (1, t_val)
    elif c_have and d_have and not s_have:
        nxt["s"] = (1, 1 - (c_val & d_val))
    elif s_have:
        nxt["out"] = (1, s_val)
        for name in ("a", "b", "t", "c", "d"):
            nxt[name] = (0, state[name][1])
        nxt["s"] = (0, s_val)
    return nxt
