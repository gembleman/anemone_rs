import argparse
import pathlib
import re
import sys

PANIC = re.compile(r"\.unwrap\(\)|\.expect\(|unreachable!|panic!\(|todo!|unimplemented!")


def test_only_ranges(lines):
    excluded = set()
    index = 0
    while index < len(lines):
        if lines[index].strip() != "#[cfg(test)]":
            index += 1
            continue

        cursor = index + 1
        while cursor < len(lines) and lines[cursor].lstrip().startswith("#["):
            cursor += 1
        if cursor >= len(lines):
            break

        excluded.update(range(index, cursor + 1))

        if lines[cursor].rstrip().endswith(";"):
            index = cursor + 1
            continue

        depth = lines[cursor].count("{") - lines[cursor].count("}")
        while depth > 0 and cursor + 1 < len(lines):
            cursor += 1
            excluded.add(cursor)
            depth += lines[cursor].count("{") - lines[cursor].count("}")
        index = cursor + 1
    return excluded


def scan(path):
    lines = path.read_text(encoding="utf-8").split("\n")
    excluded = test_only_ranges(lines)
    hits = []
    for number, line in enumerate(lines):
        if number in excluded:
            continue
        if line.lstrip().startswith("//"):
            continue
        if PANIC.search(line):
            hits.append((number + 1, line.strip()))
    return hits


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--path", default="src", help="검사할 디렉터리")
    args = parser.parse_args()

    total = 0
    for source in sorted(pathlib.Path(args.path).rglob("*.rs")):
        for number, text in scan(source):
            print(f"{source}:{number}: {text}")
            total += 1
    return 1 if total else 0


if __name__ == "__main__":
    sys.exit(main())
