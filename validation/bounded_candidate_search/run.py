"""Run a local comparison with `python3 -m validation.bounded_candidate_search.run`."""

import argparse
import os
from pathlib import Path

from . import evaluator as ev
from .experiment import Experiment, Refused, private_cases

PUBLIC = ((0, 1), (1, 2), (0xffffffff, 5), (0x80000000, 0xffffffff))
FIRST = {
    "identity": b'["add",["x"],["const",0]]',
    "sum": b'["add",["add",["x"],["y"]],["const",0]]',
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    run = commands.add_parser("run", help="Use only local JSON term files as proposals")
    run.add_argument("--out", type=Path, required=True)
    run.add_argument("--task", choices=FIRST, default="identity")
    run.add_argument("--attempts", type=int, default=12)
    run.add_argument("--feedback", type=int)
    run.add_argument("--enumeration-seed", type=int, default=0)
    run.add_argument("--proposal", type=Path, action="append", default=[])
    replay = commands.add_parser("replay", help="Check an existing seal without new proposals")
    replay.add_argument("--out", type=Path, required=True)
    replay.add_argument("--contract-sha256", required=True)
    args = parser.parse_args()

    try:
        if args.command == "replay":
            Experiment(args.out, args.contract_sha256).replay()
            print("Replay matched the sealed report.")
            return
        if len(args.proposal) + 1 > args.attempts:
            raise Refused("attempt_budget")
        seed = os.urandom(32)
        trial = Experiment.freeze(
            args.out, task=args.task, first=FIRST[args.task],
            public=PUBLIC, private=private_cases(PUBLIC, seed), private_seed=seed,
            attempts=args.attempts, feedback=args.attempts if args.feedback is None else args.feedback,
            enumeration_seed=args.enumeration_seed,
        )
        for path in args.proposal:
            with path.open("rb") as source:
                trial.submit(source.read(ev.MAX_BYTES + 1))
        for _ in range(args.attempts - 1):
            trial.enumerate_next()
        trial.finalize()
    except (OSError, ValueError) as exc:
        parser.exit(1, f"Comparison refused: {exc}\n")
    print(trial.identity)


if __name__ == "__main__":
    main()
