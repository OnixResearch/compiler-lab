"""Check documentation links and anchors.

Run: python3 nix/check-docs.py

The command fails on a missing relative link or anchor.
It also checks research-branch evidence links against the local git ref, when that ref exists.
Every shell block must also parse, so a stale command cannot ship.
"""

import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DOCUMENTS = [ROOT / "README.md"] + sorted((ROOT / "docs").glob("*.md"))
EXTERNAL = re.compile(r"https://github\.com/brittonr/compiler-lab/(?:blob|tree)/research/learned-compiler/(\S+?)(?=[)\s#])")


def slugs(text):
    """Return the GitHub-style anchors of one Markdown document."""
    headings = set()
    for line in text.split("\n"):
        match = re.match(r"^#{1,6}\s+(.*)$", line)
        if match:
            title = match.group(1).strip().lower()
            title = re.sub(r"[^a-z0-9 _-]", "", title)
            headings.add(title.replace(" ", "-"))
    return headings


def research_tree():
    """Return the files of the research branch, or None when the local ref is absent."""
    result = subprocess.run(
        ["git", "ls-tree", "-r", "--name-only", "origin/research/learned-compiler"],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        return None
    return set(result.stdout.split())


SHELL_BLOCK = re.compile(r"^```sh\n(.*?)^```$", re.S | re.M)


def shell_problems(document, text):
    """Return one problem for each shell block that bash cannot parse."""
    problems = []
    for block in SHELL_BLOCK.findall(text):
        result = subprocess.run(
            ["bash", "-n", "/dev/stdin"], input=block, capture_output=True, text=True
        )
        if result.returncode != 0:
            first = block.strip().split("\n")[0][:60]
            problems.append(
                f"{document.relative_to(ROOT)}: shell block does not parse: {first}"
            )
    return problems


def main():
    problems = []
    tree = research_tree()
    for document in DOCUMENTS:
        text = document.read_text()
        for match in re.finditer(r"\[[^\]]*\]\(([^)\s]+)\)", text):
            link = match.group(1)
            target, _, anchor = link.partition("#")
            anchor = f"#{anchor}" if anchor else ""
            if target.startswith(("http://", "https://", "mailto:")):
                continue
            path = (document.parent / target).resolve() if target else document
            if not path.exists():
                problems.append(f"{document.relative_to(ROOT)}: missing link {target}")
                continue
            if anchor and anchor[1:] not in slugs(path.read_text()):
                problems.append(f"{document.relative_to(ROOT)}: missing anchor {target}{anchor}")
        problems.extend(shell_problems(document, text))
        for match in EXTERNAL.finditer(text):
            if tree is None:
                continue
            path = match.group(1).rstrip("/")
            # <!-- ste-disable-next-line semicolon -->
            if path not in tree and not any(name.startswith(path + "/") for name in tree):
                problems.append(f"{document.relative_to(ROOT)}: missing research evidence {path}")
    if problems:
        print("\n".join(problems))
        return 1
    print(f"Checked {len(DOCUMENTS)} documents")
    return 0


if __name__ == "__main__":
    sys.exit(main())
