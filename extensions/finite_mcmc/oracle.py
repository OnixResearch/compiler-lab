"""Enumerate original factor tables and check exact finite transitions."""

from collections import deque
from itertools import product
from math import gcd

from .profile import (
    Budget,
    fraction,
    model_identity,
    require,
    topology_identity,
    validate_model,
)


def enumerate_model(model, budget=None):
    """Return exact joint probabilities and all free-variable conditionals."""
    budget = budget or Budget()
    metadata = validate_model(model, budget)
    names = metadata["variables"]
    dimensions = metadata["dimensions"]
    positions = {name: position for position, name in enumerate(names)}
    evidence = {
        positions[name]: metadata["domains"][name].index(label)
        for name, label in model["evidence"].items()
    }
    tables = [
        [fraction(value, budget, positive=True, stage="enumeration") for value in factor["table"]]
        for factor in model["factors"]
    ]
    states = []
    weights = []
    total = budget.rational(0, "enumeration")
    for assignment in product(*(range(size) for size in dimensions)):
        budget.tick(stage="enumeration")
        if any(assignment[position] != label for position, label in evidence.items()):
            continue
        weight = budget.rational(1, "enumeration")
        for factor, table in zip(model["factors"], tables):
            offset = 0
            for name in factor["scope"]:
                budget.tick(stage="enumeration")
                position = positions[name]
                offset = offset * dimensions[position] + assignment[position]
            weight = budget.mul(weight, table[offset], "enumeration")
        require(weight > 0, "The original joint mass must be positive.", stage="enumeration")
        states.append(list(assignment))
        weights.append(weight)
        total = budget.add(total, weight, "enumeration")
    require(len(states) == metadata["state_count"],
            "The admitted state count differs from the original enumeration.", stage="enumeration")
    target = [budget.div(weight, total, "enumeration") for weight in weights]
    conditionals = {}
    for name in metadata["free_variables"]:
        position = positions[name]
        groups = {}
        for state, weight in zip(states, weights):
            budget.tick(stage="conditional")
            context = tuple(state[:position] + state[position + 1:])
            if context not in groups:
                groups[context] = [None] * dimensions[position]
            groups[context][state[position]] = weight
        rows = {}
        for context, values in groups.items():
            require(all(value is not None for value in values),
                    "An original conditional lacks a categorical state.", stage="conditional")
            denominator = budget.rational(0, "conditional")
            for value in values:
                denominator = budget.add(denominator, value, "conditional")
            rows[context] = [budget.div(value, denominator, "conditional") for value in values]
        conditionals[name] = []
        for state in states:
            budget.tick(stage="conditional")
            context = tuple(state[:position] + state[position + 1:])
            conditionals[name].append(list(rows[context]))
    return {
        "model_sha256": model_identity(model),
        "topology_sha256": topology_identity(model),
        "states": states,
        "target": target,
        "conditionals": conditionals,
        "budget": budget.summary(),
    }


def _distances(adjacency, budget, stage):
    distances = [-1] * len(adjacency)
    distances[0] = 0
    pending = deque([0])
    while pending:
        source = pending.popleft()
        budget.tick(stage=stage)
        for destination in adjacency[source]:
            budget.tick(stage=stage)
            if distances[destination] == -1:
                distances[destination] = distances[source] + 1
                pending.append(destination)
    return distances


def check_transition(target, matrix, budget=None):
    """Check exact stationarity and report separate finite support conditions."""
    budget = budget or Budget()
    require(type(target) in (list, tuple) and len(target) > 0,
            "The exact target must be a nonempty vector.", stage="transition")
    size = len(target)
    require(size <= budget.limits["max_states"],
            "The transition state budget is exhausted.", "exhausted", "transition")
    require(type(matrix) in (list, tuple) and len(matrix) == size,
            "The transition matrix height differs from the target.", stage="transition")
    for row in matrix:
        budget.tick(stage="transition")
        require(type(row) in (list, tuple) and len(row) == size,
                "The transition matrix width differs from the target.", stage="transition")
    exact_target = []
    total = budget.rational(0, "transition")
    for value in target:
        value = budget.rational(value, "transition")
        require(value > 0, "The exact target masses must be positive.", stage="transition")
        exact_target.append(value)
        total = budget.add(total, value, "transition")
    require(total == 1, "The exact target masses must sum to one.", stage="transition")
    budget.reserve_matrix(size * size, "transition")
    exact_matrix = []
    outgoing = [[] for _ in range(size)]
    incoming = [[] for _ in range(size)]
    edges = 0
    self_loops = []
    for source, row in enumerate(matrix):
        exact_row = []
        row_total = budget.rational(0, "transition")
        for destination, value in enumerate(row):
            value = budget.rational(value, "transition")
            require(value >= 0, "A transition entry is negative.", "fail", "transition")
            exact_row.append(value)
            row_total = budget.add(row_total, value, "transition")
            if value > 0:
                outgoing[source].append(destination)
                incoming[destination].append(source)
                edges += 1
                if source == destination:
                    self_loops.append(source)
        require(row_total == 1, "A transition row does not sum to one.", "fail", "transition")
        exact_matrix.append(exact_row)
    for destination in range(size):
        mass = budget.rational(0, "stationarity")
        for source in incoming[destination]:
            mass = budget.add(mass, budget.mul(exact_target[source], exact_matrix[source][destination],
                                             "stationarity"), "stationarity")
        require(mass == exact_target[destination],
                f"The transition changes target mass at state {destination}.", "fail", "stationarity")
    forward = _distances(outgoing, budget, "reachability")
    backward = _distances(incoming, budget, "reachability")
    connected = all(distance >= 0 for distance in forward) and all(distance >= 0 for distance in backward)
    period = None
    if connected:
        period = 0
        for source, destinations in enumerate(outgoing):
            for destination in destinations:
                budget.tick(stage="aperiodicity")
                period = gcd(period, abs(forward[source] + 1 - forward[destination]))
    elif len(self_loops) == size:
        period = 1
    witness = None
    for source in range(size):
        for destination in range(source + 1, size):
            budget.tick(stage="detailed_balance")
            forward_mass = budget.mul(exact_target[source], exact_matrix[source][destination], "detailed_balance")
            backward_mass = budget.mul(exact_target[destination], exact_matrix[destination][source], "detailed_balance")
            if forward_mass != backward_mass:
                witness = {"source": source, "destination": destination,
                           "forward_mass": forward_mass, "backward_mass": backward_mass}
                break
        if witness is not None:
            break
    return {
        "stationarity": {"passed": True, "states_checked": size},
        "support": {"states": size, "positive_edges": edges},
        "reachability": {"passed": connected, "strongly_connected": connected,
                         "root": 0, "forward_distances": forward, "reverse_distances": backward},
        "aperiodicity": {"passed": period == 1, "period": period, "self_loop_states": self_loops,
                         "scope": "finite transition support",
                         "method": "directed-cycle-length-gcd" if connected else "all-state-self-loops"},
        "detailed_balance": {"holds": witness is None, "witness": witness,
                             "required_for_acceptance": False},
        "budget": budget.summary(),
    }
