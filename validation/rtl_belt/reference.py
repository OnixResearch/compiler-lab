"""A reference model for the belt component.

Entry 0 is the newest. Reads observe the pre-edge state. At an enabled edge,
valid completions insert in port order and older entries advance.
"""


def initial():
    return {"entries": [(0, 0)] * 8}  # (valid, data)


def reset(state):
    return initial()


def step(state, commit_en, c0, c1, rst=0):
    if rst:
        return initial()
    entries = list(state["entries"])
    if not commit_en:
        return {"entries": entries}
    inserts = [(c0[0], c0[1]), (c1[0], c1[1])]
    inserted = [item for item in inserts if item[0]]
    if not inserted:
        return {"entries": entries}
    shifted = [(0, 0)] * len(inserted) + entries[: 8 - len(inserted)]
    for index, item in enumerate(inserted):
        shifted[index] = item
    return {"entries": shifted}


def read(state, sel):
    if 0 <= sel < 8:
        valid, data = state["entries"][sel]
        return valid, (data if valid else 0)
    return 0, 0
