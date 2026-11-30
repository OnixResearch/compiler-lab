#!/usr/bin/env python3
"""Index local campaign evidence and query distinct case rates and measurement series."""

import argparse
import json
from pathlib import Path
import sqlite3

import campaign_history


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    ingest = commands.add_parser("ingest", help="Index a final report or an explicit checkpoint",
                                 description=campaign_history.__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ingest.add_argument("--db", type=Path, required=True, help="Local SQLite index")
    ingest.add_argument("--run-key", required=True, help="Stable key for this run across all snapshots")
    ingest.add_argument("--partial", action="store_true", help="Index only the checkpoint's committed prefix")
    ingest.add_argument("--measurements", type=Path, help="Optional digest-bound measurement receipt")
    ingest.add_argument("source", type=Path, help="campaign.json or, with --partial, campaign-progress.json")

    query = commands.add_parser("query", help="Read a versioned JSON snapshot without changing the index")
    query.add_argument("--db", type=Path, required=True, help="Local SQLite index")
    query.add_argument("--state", choices=("final", "partial", "all"), default="final",
                       help="Select run state (default: final)")
    query.add_argument("--since", help="Inclusive ISO 8601 date or timezone-qualified timestamp")
    query.add_argument("--until", help="Exclusive ISO 8601 date or timezone-qualified timestamp")
    query.add_argument("--lane", help="Exact campaign lane")
    query.add_argument("--compiler-tool", help="Exact measured tool name")
    query.add_argument("--compiler-version", help="Exact measured version")
    query.add_argument("--compiler-build", help="Exact measured executable or build identity")
    query.add_argument("--local-paths", action="store_true", help="Include private provenance paths")
    args = parser.parse_args(argv)
    try:
        if args.command == "ingest":
            result = campaign_history.ingest(args.db, args.source, run_key=args.run_key,
                                             partial=args.partial, measurements=args.measurements)
        else:
            result = campaign_history.query(args.db, state=args.state, since=args.since, until=args.until,
                                            lane=args.lane, compiler_tool=args.compiler_tool,
                                            compiler_version=args.compiler_version,
                                            compiler_build=args.compiler_build, local_paths=args.local_paths)
    except (OSError, ValueError, RecursionError, sqlite3.Error) as error:
        parser.error(str(error))
    print(json.dumps(result, ensure_ascii=True, allow_nan=False, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
