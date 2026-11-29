#!/usr/bin/env python3
"""Write the license notices of every Rust crate compiled into the app.

    python scripts/third-party-licenses.py [--target x86_64-pc-windows-msvc] [--out FILE]

Walks `cargo metadata` from the `synclone-app` package through its normal
(not dev or build) dependencies for one target, and writes one text file:
each crate's name, version, license expression and repository, followed by
the license and notice files the crate ships (LICENSE*, COPYING*, NOTICE*).
MIT and Apache-2.0 both ask for their notices to travel with binaries; the
installer bundles the result (D-036). Fails if a crate ships no license file
and declares no license, so nothing is silently left out.
"""

import argparse
import json
import os
import subprocess
import sys

ROOT_PACKAGE = "synclone-app"
NOTICE_PREFIXES = ("license", "licence", "copying", "notice", "unlicense", "copyright")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--target", default="x86_64-pc-windows-msvc")
    ap.add_argument("--out", default=os.path.join("target", "licenses", "THIRD-PARTY-LICENSES.txt"))
    args = ap.parse_args()

    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", args.target]
        )
    )
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    workspace = set(meta["workspace_members"])
    root = next(i for i, p in pkgs.items() if p["name"] == ROOT_PACKAGE and i in workspace)

    seen, stack = set(), [root]
    while stack:
        i = stack.pop()
        if i in seen:
            continue
        seen.add(i)
        for dep in nodes[i]["deps"]:
            kinds = [k.get("kind") for k in dep["dep_kinds"]]
            if None in kinds:  # a normal dependency (not dev, not build)
                stack.append(dep["pkg"])

    crates = sorted((pkgs[i] for i in seen if i not in workspace), key=lambda p: (p["name"], p["version"]))
    missing = []
    out = [
        "Third-party software in Synclone",
        "================================",
        "",
        "Synclone itself is licensed under MIT OR Apache-2.0 (LICENSE-MIT, LICENSE-APACHE).",
        "The bundled rclone binary's notice is in rclone-COPYING.txt.",
        f"Below: the {len(crates)} Rust crates compiled into Synclone.exe, with the license",
        "and notice files each one ships.",
        "",
    ]
    for p in crates:
        d = os.path.dirname(p["manifest_path"])
        files = sorted(
            f for f in os.listdir(d) if f.lower().startswith(NOTICE_PREFIXES) and os.path.isfile(os.path.join(d, f))
        )
        lic = p.get("license") or ""
        if not files and not lic:
            missing.append(f'{p["name"]} {p["version"]}')
        out.append("=" * 78)
        out.append(f'{p["name"]} {p["version"]}')
        out.append(f"License: {lic or '(see files below)'}")
        if p.get("repository"):
            out.append(f'Source: {p["repository"]}')
        out.append("=" * 78)
        for f in files:
            with open(os.path.join(d, f), encoding="utf-8", errors="replace") as fh:
                text = fh.read().strip()
            out += ["", f"--- {f} ---", "", text]
        if not files:
            out += ["", f"(No license file in the published crate; its license is {lic}.)"]
        out.append("")
    if missing:
        sys.exit("crates with no license information: " + ", ".join(missing))
    os.makedirs(os.path.dirname(args.out) or ".", exist_ok=True)
    with open(args.out, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("\n".join(out) + "\n")
    print(f"{args.out}: {len(crates)} crates")


if __name__ == "__main__":
    main()
