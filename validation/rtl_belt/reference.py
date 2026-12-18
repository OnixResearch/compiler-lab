"""A reference model for the belt component.

Entry 0 is the newest. Reads observe the pre-edge state. At an enabled edge,
valid completions insert in port order and older entries advance.
"""


def initial(capacity=8):
    return {"entries": [(0, 0)] * capacity}  # (valid, data)


def reset(state, capacity=8):
    return initial(capacity)


def step(state, commit_en, c0, c1, rst=0, capacity=8):
    if rst:
        return initial(capacity)
    entries = list(state["entries"])
    if not commit_en:
        return {"entries": entries}
    inserts = [(c0[0], c0[1]), (c1[0], c1[1])]
    inserted = [item for item in inserts if item[0]]
    if not inserted:
        return {"entries": entries}
    shifted = [(0, 0)] * len(inserted) + entries[: capacity - len(inserted)]
    for index, item in enumerate(inserted):
        shifted[index] = item
    return {"entries": shifted}


def read(state, sel):
    if 0 <= sel < len(state["entries"]):
        valid, data = state["entries"][sel]
        return valid, (data if valid else 0)
    return 0, 0
