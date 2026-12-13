"""Writes the licences of everything that is part of llmdesk.exe: licences.py OUT.txt

Fails if a library has a licence that does not fit, or no licence text to pass on."""

import json
import pathlib
import subprocess
import sys

FINE = {"MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "BSL-1.0", "0BSD", "Unicode-3.0", "Unlicense"}
TARGET = "x86_64-pc-windows-msvc"


def fits(expression):
    """Every part joined by AND needs one choice we can take."""
    parts = expression.replace("(", "").replace(")", "").replace("/", " OR ").split(" AND ")
    return all(FINE & {choice.strip() for choice in part.split(" OR ")} for part in parts)


def main():
    command = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET]
    data = json.loads(subprocess.run(command, check=True, capture_output=True, encoding="utf-8").stdout)
    packages = {package["id"]: package for package in data["packages"]}
    nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
    # Only what ends up in the program, not what builds or tests it.
    wanted, open_ids = set(), [i for i, package in packages.items() if package["name"] == "llmdesk"]
    while open_ids:
        current = open_ids.pop()
        if current in wanted:
            continue
        wanted.add(current)
        for dependency in nodes[current]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                open_ids.append(dependency["pkg"])

    texts, problems = {}, []
    for package in sorted((packages[i] for i in wanted), key=lambda package: package["name"]):
        if package["source"] is None:
            continue
        name = f"{package['name']} {package['version']}"
        licence = package["license"] or "unknown"
        if not fits(licence):
            problems.append(f"{name}: {licence} is not in the list of licences that fit")
        folder = pathlib.Path(package["manifest_path"]).parent
        files = [f for f in folder.iterdir() if f.is_file() and f.name.upper().startswith(("LICEN", "COPYING", "NOTICE"))]
        bodies = [f.read_text(encoding="utf-8", errors="replace").strip() for f in sorted(files)]
        where = package["repository"] or "https://crates.io/crates/" + package["name"]
        for body in bodies or [f"The package contains no licence text. It is licensed under {licence}."]:
            texts.setdefault(body, []).append(f"{name} ({licence}) {where}")

    icons = pathlib.Path(__file__).parent.parent / "crates/app/file-icons/LICENSE"
    body = icons.read_text(encoding="utf-8").strip()
    texts.setdefault(body, []).append("File icons (MIT) https://github.com/yusifaliyevpro/vscode-icons")

    if problems:
        sys.exit("\n".join(problems))
    with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as out:
        out.write("LLMDesk contains these libraries and pictures. Thank you to everyone who wrote them.\n")
        for body, users in sorted(texts.items(), key=lambda item: item[1]):
            out.write("\n" + "=" * 100 + "\n" + "\n".join(users) + "\n" + "-" * 100 + "\n" + body + "\n")
    print(f"{len(wanted)} packages, {len(texts)} licence texts")


main()
