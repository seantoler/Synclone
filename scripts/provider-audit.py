#!/usr/bin/env python3
"""Audit every storage type of the pinned rclone for what Synclone needs.

    python scripts/provider-audit.py [--rclone PATH] [--source DIR] [--check]

Writes docs/PROVIDER_AUDIT.md (the table people read) and
docs/provider-audit.json (the same facts for programs), DECISIONS.md D-050.

Where each column comes from:

* rclone itself. `rclone config providers` prints, for every storage type,
  the facts rclone's own integration tests measured against a real account
  of that service ("Overview": hashes, time precision, features, tier).
  rclone is run with RCLONE_CONFIG pointing at an empty temporary file: no
  account is used and nothing is sent anywhere.
* rclone's source, for the one fact the above does not carry: whether a
  file has an ID that stays the same through a rename. `--source DIR` (a
  checkout of rclone at the pinned tag) lists the storage types whose
  objects implement `ID()`, and saves the list in scripts/rclone-file-ids.txt
  so that the audit can be regenerated without the source.
* documentation and reasoning, for the notes (NOTES below) and for which of
  the groups a type is put in. Every such line is marked "doc" in the table.

`--check` regenerates in memory and fails if the files in docs/ differ:
CI runs it, so the audit cannot drift from the pinned rclone.
"""

import argparse
import json
import os
import platform
import re
import subprocess
import sys
import tempfile

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MD = os.path.join(REPO, "docs", "PROVIDER_AUDIT.md")
JS = os.path.join(REPO, "docs", "provider-audit.json")
IDS = os.path.join(REPO, "scripts", "rclone-file-ids.txt")

# rclone's fs.ModTimeNotSupported: 100 years, in nanoseconds.
NOT_SUPPORTED = 100 * 365 * 24 * 3600 * 10**9

# The hashes Synclone's engine uses, in its order of preference
# (synclone-rclone FsInfo::preferred_hash). Any other hash is used too.
PREFERRED = ["sha1", "md5", "sha256", "quickxor", "dropbox"]

# Synclone's three priority services (PLAN.md).
TESTED = {"onedrive": "retested by the owner", "drime": "retested by the owner",
          "drive": "priority service, awaiting its first live retest"}

# Storage types that are not a place to keep a synced folder. (doc)
NOT_A_DRIVE = {
    "memory": "lives in rclone's memory and is gone when it stops",
    "http": "read-only: a web server's file listing",
    "doi": "read-only: a published dataset",
    "internetarchive": "an archive for publishing: items cannot be renamed and changes take minutes to appear",
    "google photos": "a photo library, not a folder: files are re-encoded, sizes are not reported, nothing can be changed in place",
    "imagekit": "an image delivery service: no times, no content hashes, no renames",
    "cloudinary": "an image delivery service: files are transformed on the way",
    "local": "a folder on this computer; nothing to sync with",
    "sia": "a storage network's node, not an account with folders; no renames",
    "tardigrade": "the old name of storj",
    "netstorage": "a content delivery network's storage: no renames, slow to list",
    "linkbox": "a file-sharing site: no renames, no times",
}

# Hand-written notes, from rclone's documentation of each type and from what
# Synclone measured. (doc)
NOTES = {
    "onedrive": "Business and SharePoint libraries rewrite Office files after upload, so Synclone compares those by size and time (D-019).",
    "drime": "Its time is the entry's, not the content's: it moves at a rename and after an upload. Synclone asks Drime for its own name of the content (D-048).",
    "drive": "Google Docs, Sheets and Slides are not files: they have no size and are exported, not downloaded. Two files may share a name.",
    "webdav": "Depends on the vendor option. Nextcloud and ownCloud: SHA-1 or MD5 and kept times (rclone measured Nextcloud). Any other server: often no hash and no kept times. See docs/plans/webdav.md.",
    "mega": "Two files may share a name. No hashes rclone can use and times are not kept.",
    "ftp": "No hashes. Times are kept only on servers that let a client set them; on others Synclone finds out when the drive is connected and reads back when in doubt.",
    "sftp": "Hashes need shell access (md5sum or sha1sum on the server) and are slow, so Synclone does not use them: size and time.",
    "smb": "No hashes: size and time.",
    "s3": "No real folders (an empty folder does not exist), no rename (a rename is a copy and a delete), large uploads have no MD5, reading a file's time costs a request per file.",
    "b2": "No real folders, no rename (a copy and a delete). Old versions are kept unless hard delete is set.",
    "azureblob": "No real folders, no rename (a copy and a delete).",
    "google cloud storage": "No real folders, no rename (a copy and a delete).",
    "swift": "No real folders, no rename (a copy and a delete).",
    "oracleobjectstorage": "No real folders; a folder cannot be renamed.",
    "qingstor": "No real folders, no rename, times are not kept.",
    "storj": "No hashes, no real folders; a folder cannot be renamed.",
    "dropbox": "Some names are refused (desktop.ini, names ending in a space), and so are some files (copyright blocks).",
    "box": "Names that differ only in case are one name.",
    "pcloud": "Stable IDs and change notices; a good candidate.",
    "jottacloud": "No change notices: changes are found by looking.",
    "protondrive": "End-to-end encrypted, through an unofficial library; rclone rates it low for reliability.",
    "iclouddrive": "rclone has not measured it (no test account). Sign-in needs a code from a trusted Apple device or phone, and again whenever Apple ends the session.",
    "sharefile": "rclone has not measured it (no test account).",
    "fichier": "Two files may share a name; times are not kept; its hash (Whirlpool) is slow to compute here.",
    "putio": "Two files may share a name. Its hash is CRC-32, which catches accidents, not every change.",
    "gofile": "Two files may share a name.",
    "ulozto": "Two files may share a name.",
    "pikpak": "Times cannot be set after an upload. Some files have no MD5 on the service; those are compared as on a service with none.",
    "huaweidrive": "Times are not kept.",
    "kdrive": "Large files have no hash rclone can compare; those are compared by size and time. A file written over keeps its old versions, which count against the quota.",
    "seafile": "No hashes and times are not kept. Encrypted libraries need a password per library.",
    "zoho": "No hashes and times are not kept. Documents made in Zoho's editors are not plain files.",
    "sugarsync": "No hashes and times are not kept.",
    "premiumizeme": "No hashes and times are not kept.",
    "internxt": "No hashes, times are not kept, no rename.",
    "filelu": "rclone's documentation says MD5 and modified times; what rclone measured says neither. Treated as neither until someone tries it. A folder cannot be renamed.",
    "shade": "No hashes and times are not kept.",
    "hdfs": "A cluster file system: no hashes; size and time.",
    "filefabric": "No hashes; size and time.",
    "quatrix": "No hashes; size and time.",
    "koofr": "Also reaches Digi Storage and other Koofr-based services.",
    "crypt": "Encrypts another storage. A file is not the file the service sees: its ID, and Drime's content name, do not apply (D-048).",
    "alias": "A short name for a folder of another storage; behaves as that storage, but Synclone records its type as alias.",
    "union": "Several storages shown as one; which copy answers depends on its policies.",
    "combine": "Several storages shown as folders of one.",
    "chunker": "Splits large files; a file is several files on the service.",
    "compress": "Compresses files; sizes on the service are not the files' sizes.",
    "hasher": "Adds stored hashes to a storage that has none.",
    "cache": "Deprecated by rclone.",
    "archive": "Reads archive files as folders; read-only.",
}


def find_rclone(given):
    if given:
        return given
    env = os.environ.get("SYNCLONE_RCLONE")
    if env:
        return env
    arch = {"x86_64": "amd64", "amd64": "amd64", "arm64": "arm64", "aarch64": "arm64"}.get(platform.machine().lower(), "amd64")
    osname = {"windows": "windows", "darwin": "osx", "linux": "linux"}[platform.system().lower()]
    exe = "rclone.exe" if osname == "windows" else "rclone"
    return os.path.join(REPO, "vendor", "rclone", f"{osname}-{arch}", exe)


def run_rclone(rclone, args):
    """Run rclone with an empty temporary config: no account is touched."""
    with tempfile.TemporaryDirectory() as tmp:
        conf = os.path.join(tmp, "empty.conf")
        open(conf, "w").close()
        env = dict(os.environ, RCLONE_CONFIG=conf)
        return subprocess.run([rclone] + args, env=env, capture_output=True, text=True, encoding="utf-8", check=True).stdout


def ids_from_source(source):
    """Storage types whose objects implement ID() string (rclone's fs.IDer)."""
    found = set()
    pattern = re.compile(r"^func \([a-z]+ \*?[A-Za-z]+\) ID\(\) string", re.M)
    backend = os.path.join(source, "backend")
    for name in sorted(os.listdir(backend)):
        for root, _dirs, files in os.walk(os.path.join(backend, name)):
            for f in files:
                if f.endswith(".go") and not f.endswith("_test.go"):
                    with open(os.path.join(root, f), encoding="utf-8", errors="replace") as fh:
                        if pattern.search(fh.read()):
                            found.add(name)
    return sorted(found)


# Folder names in rclone's source that differ from the type's name.
SOURCE_DIR = {"google cloud storage": "googlecloudstorage", "google photos": "googlephotos", "tardigrade": "storj"}


def precision_text(ns, measured):
    if not measured:
        return "not measured"
    if ns >= NOT_SUPPORTED:
        return "not kept"
    for unit, size in (("s", 10**9), ("ms", 10**6), ("us", 10**3), ("ns", 1)):
        if ns >= size:
            return f"{ns // size} {unit}"
    return "1 ns"


def audit(rclone, id_types):
    version = run_rclone(rclone, ["version"]).splitlines()[0].strip()
    providers = json.loads(run_rclone(rclone, ["config", "providers"]))
    rows = []
    for p in sorted(providers, key=lambda p: p["Name"]):
        name = p["Name"]
        o = p.get("Overview") or {}
        features = sorted(o.get("Features") or [])
        hashes = [h.lower() for h in (o.get("Hashes") or [])]
        virtual = bool(o.get("Virtual"))
        # rclone lists no features for a type it has no test account for.
        measured = bool(features) or virtual
        precision = int(o.get("Precision") or 0)
        keeps_times = measured and not virtual and precision < NOT_SUPPORTED
        slow_hash = "SlowHash" in features
        usable = [] if slow_hash else hashes
        hash_used = next((h for h in PREFERRED if h in usable), usable[0] if usable else None)
        has = lambda f: f in features  # noqa: E731
        if virtual:
            method, method_text = "wrapped", "as the storage it wraps"
        elif not measured:
            method, method_text = "unknown", "not measured by rclone; decided when the drive is connected"
        elif hash_used:
            method, method_text = "hash", f"content hash ({hash_used})"
        elif keeps_times:
            method, method_text = "time", "size and modified time"
        else:
            method, method_text = "content", "size; a new time is settled by reading the file back"
        care = []
        if not virtual and measured:
            if method == "content":
                care.append("no hash and times are not kept: a doubtful change is read back")
            if has("DuplicateFiles"):
                care.append("two files may share a name")
            # (SMB lists its shares the way object stores list buckets;
            # inside a share folders are real.)
            if has("BucketBased") and name != "smb":
                care.append("no real folders")
            if not has("Move"):
                care.append("no rename: a rename is an upload and a delete" if not has("Copy") else "no rename: a rename is a copy and a delete")
            elif not has("DirMove"):
                care.append("a folder cannot be renamed in one step")
            if not has("CanHaveEmptyDirectories"):
                care.append("empty folders are not kept")
        if name in TESTED:
            group = "tested"
        elif virtual:
            group = "wrapper"
        elif name in NOT_A_DRIVE:
            group = "not a drive"
        elif not measured or care or name == "webdav" or o.get("Tier") in ("Tier 4", "Tier 5"):
            group = "needs care"
        else:
            group = "should work"
        rows.append({
            "type": name,
            "description": p.get("Description", ""),
            "tier": o.get("Tier", ""),
            "integrity": o.get("DataIntegrity", ""),
            "measured_by_rclone": measured,
            "wrapper": virtual,
            "hashes": hashes,
            "hash_synclone_uses": hash_used,
            "slow_hash": slow_hash,
            "time_precision_ns": precision if measured and not virtual else None,
            "keeps_times": keeps_times,
            "time_precision": "as the storage it wraps" if virtual else precision_text(precision, measured),
            "file_ids": SOURCE_DIR.get(name, name) in id_types,
            "rename": has("Move"),
            "rename_folder": has("DirMove"),
            "server_side_copy": has("Copy"),
            "change_notify": has("ChangeNotify"),
            "case_insensitive": has("CaseInsensitive"),
            "duplicate_names": has("DuplicateFiles"),
            "bucket_based": has("BucketBased"),
            "empty_folders": has("CanHaveEmptyDirectories"),
            "features": features,
            "method": method,
            "method_text": method_text,
            "group": group,
            "care": care,
            "why_not_a_drive": NOT_A_DRIVE.get(name),
            "note": NOTES.get(name, ""),
        })
    return version, rows


def yes(b):
    return "yes" if b else "no"


def render(version, rows):
    real = [r for r in rows if not r["wrapper"] and r["type"] != "tardigrade"]
    known = [r for r in real if r["measured_by_rclone"]]
    count = lambda rs, f: sum(1 for r in rs if f(r))  # noqa: E731
    names = lambda rs, f: ", ".join(r["type"] for r in rs if f(r))  # noqa: E731
    out = []
    w = out.append
    w("# Storage types of the pinned rclone, audited for Synclone")
    w("")
    w(f"Generated by `scripts/provider-audit.py` from `{version}`. Do not edit by hand: change the script and run it again (CI fails if this file and the script disagree). What the groups mean for a user is in [PROVIDERS.md](PROVIDERS.md); the decisions are in DECISIONS.md D-050.")
    w("")
    w("**Where the facts come from.** Hashes, time precision, rename, folder rename, server-side copy, change notices, case, duplicate names and \"no real folders\" are rclone's own: `rclone config providers` prints what rclone's integration tests measured against a real account of each service. File IDs come from rclone's source (which types implement `ID()`), saved in `scripts/rclone-file-ids.txt`. The notes, the group and \"not a place for a synced folder\" are from rclone's documentation and from reasoning, not from a test against the service: they are marked *doc*. Nothing here was tried against a real account except OneDrive and Drime.")
    w("")
    w("## Headline numbers")
    w("")
    w(f"- {len(rows)} storage types: {count(rows, lambda r: r['wrapper'])} wrap another storage, 1 is an old name (tardigrade), {len(real)} reach a service or a protocol.")
    w(f"- Of those {len(real)}, rclone has measured {len(known)}; not measured: {names(real, lambda r: not r['measured_by_rclone'])}.")
    w(f"- A content hash Synclone uses: {count(known, lambda r: r['method'] == 'hash')}. A hash only by running a command on the server, which Synclone does not use: {names(known, lambda r: r['slow_hash'] and r['hashes'])}.")
    w(f"- No usable hash, but modified times are kept (size and time): {count(known, lambda r: r['method'] == 'time')}: {names(known, lambda r: r['method'] == 'time')}.")
    w(f"- No usable hash and times are not kept (a doubtful change is read back): {count(known, lambda r: r['method'] == 'content')}: {names(known, lambda r: r['method'] == 'content')}.")
    w(f"- A hash, but times are not kept: {names(known, lambda r: r['method'] == 'hash' and not r['keeps_times'])}.")
    w(f"- File IDs that survive a rename: {count(real, lambda r: r['file_ids'])} of {len(real)}.")
    w(f"- No rename of a file on the service: {count(known, lambda r: not r['rename'])}: {names(known, lambda r: not r['rename'])}.")
    w(f"- Two files may share a name: {names(known, lambda r: r['duplicate_names'])}.")
    w(f"- Can announce changes to rclone (Synclone does not use this yet; it looks): {names(known, lambda r: r['change_notify'])}.")
    w(f"- Groups: tested {count(rows, lambda r: r['group'] == 'tested')}, should work {count(rows, lambda r: r['group'] == 'should work')}, needs care {count(rows, lambda r: r['group'] == 'needs care')}, not a place for a synced folder {count(rows, lambda r: r['group'] == 'not a drive')}, wrappers {count(rows, lambda r: r['group'] == 'wrapper')}.")
    w("")
    w("## How Synclone tells a changed file from an unchanged one")
    w("")
    w("Decided per drive when it is connected, from what rclone reports for that account (not from this table, which says what to expect), logged and shown in the drive's details:")
    w("")
    w("1. **Content hash**, when the service has one rclone can read without running a command on the server.")
    w("2. **Size and modified time**, when there is no such hash and the service keeps the time a file is given.")
    w("3. **Size, and the file read back when in doubt**, when there is neither: the service's time is then its own (the upload's, or the entry's), so a new time on a file of the same size is settled by reading the cloud's copy and comparing it with what was synced, before it is taken as changed or as unchanged.")
    w("")
    for title, group in (("Tested", "tested"), ("Should work, not tested", "should work"), ("Needs care", "needs care")):
        w(f"## {title}")
        w("")
        w("| Type | Compared by | Hashes | Times | File IDs | Rename (file / folder) | Announces changes | Tier | Needs care because | Note (*doc*) |")
        w("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
        for r in rows:
            if r["group"] != group:
                continue
            hashes = ", ".join(r["hashes"]) or "none"
            if r["slow_hash"] and r["hashes"]:
                hashes += " (by a command on the server; not used)"
            if not r["measured_by_rclone"]:
                hashes = "not measured"
            rename = f"{yes(r['rename'])} / {yes(r['rename_folder'])}" if r["measured_by_rclone"] else "not measured"
            notify = yes(r["change_notify"]) if r["measured_by_rclone"] else "not measured"
            note = TESTED.get(r["type"], "")
            note = (note[0].upper() + note[1:] + ". " if note else "") + r["note"]
            w(f"| {r['type']} | {r['method_text']} | {hashes} | {r['time_precision']} | {yes(r['file_ids'])} | {rename} | {notify} | {r['tier'].replace('Tier ', '')} | {'; '.join(r['care'])} | {note} |")
        w("")
    w("## Not a place for a synced folder (*doc*)")
    w("")
    w("| Type | Why |")
    w("| --- | --- |")
    for r in rows:
        if r["group"] == "not a drive":
            w(f"| {r['type']} | {r['why_not_a_drive']} |")
    w("")
    w("## Wrappers")
    w("")
    w("These sit on top of another storage. Synclone records such a drive's type as the wrapper's, asks rclone what the combination can do, and compares by that; what is known about the service underneath (Drime's content names, OneDrive for Business) is not applied through a wrapper.")
    w("")
    w("| Type | Note (*doc*) |")
    w("| --- | --- |")
    for r in rows:
        if r["group"] == "wrapper":
            w(f"| {r['type']} | {r['note']} |")
    w("")
    return "\n".join(out)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rclone", help="the rclone to ask (default: the pinned copy under vendor/, or SYNCLONE_RCLONE)")
    ap.add_argument("--source", help="a checkout of rclone's source at the pinned tag: refresh the list of types with file IDs")
    ap.add_argument("--check", action="store_true", help="fail if docs/PROVIDER_AUDIT.md or docs/provider-audit.json would change")
    args = ap.parse_args()

    rclone = find_rclone(args.rclone)
    if not os.path.exists(rclone):
        sys.exit(f"rclone was not found at {rclone} (run scripts/fetch-rclone, or give --rclone)")
    if args.source:
        ids = ids_from_source(args.source)
        with open(IDS, "w", encoding="utf-8", newline="\n") as f:
            f.write("# Storage types of rclone whose files have an ID (objects implement ID()).\n")
            f.write("# Written by scripts/provider-audit.py --source <rclone source at the pinned tag>.\n")
            f.write("\n".join(ids) + "\n")
    with open(IDS, encoding="utf-8") as f:
        id_types = {line.strip() for line in f if line.strip() and not line.startswith("#")}

    version, rows = audit(rclone, id_types)
    md = render(version, rows)
    js = json.dumps({"rclone": version, "types": rows}, indent=1, ensure_ascii=False) + "\n"
    if args.check:
        bad = []
        for path, want in ((MD, md), (JS, js)):
            have = open(path, encoding="utf-8").read().replace("\r\n", "\n") if os.path.exists(path) else ""
            if have != want:
                bad.append(os.path.relpath(path, REPO))
        if bad:
            sys.exit(f"out of date: {', '.join(bad)}. Run: python scripts/provider-audit.py")
        print(f"The audit matches {version}.")
        return
    for path, text in ((MD, md), (JS, js)):
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
    print(f"Wrote {os.path.relpath(MD, REPO)} and {os.path.relpath(JS, REPO)} from {version}: {len(rows)} storage types.")


if __name__ == "__main__":
    main()
