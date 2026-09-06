import argparse
import json
import os
import pathlib
import sys


def walk(node, source, found, limit):
    cognitive = node.get("metrics", {}).get("cognitive", {}).get("sum")
    if node.get("kind") in ("function", "closure") and cognitive and cognitive > limit:
        found.append((cognitive, node.get("name"), source, node.get("start_line")))
    for child in node.get("spaces", []):
        walk(child, source, found, limit)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("json_dir", help="rust-code-analysis-cli -O json 출력 디렉터리")
    parser.add_argument("--limit", type=int, default=20, help="인지 복잡도 상한")
    args = parser.parse_args()

    found = []
    for path in pathlib.Path(args.json_dir).rglob("*.json"):
        with open(path, encoding="utf-8") as handle:
            document = json.load(handle)
        walk(document, document.get("name", str(path)), found, args.limit)

    found.sort(reverse=True)
    for cognitive, name, source, line in found:
        try:
            source = os.path.relpath(source)
        except ValueError:
            pass
        print(f"{name} (인지 {cognitive}) {source}:{line}")

    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
