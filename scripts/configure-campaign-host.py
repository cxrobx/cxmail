#!/usr/bin/env python3
"""Tell CXMail on this Mac where campaigns run (`campaign-host.json`).

Campaigns live in one Mac's database. Run this on every other Mac with the
address of CXMail Remote on the Mac that runs them, and its Campaigns screen
shows and approves those. On the Mac that runs them, add --this-mac: lists and
approvals stay local, and prepared wording is read through its own Remote.
The address is private, so it lives here and never in the repository.
Delete the file to go back to campaigns on this Mac only. Restart CXMail after
adding or removing it.
"""
import argparse
import json
import re
import sqlite3
from pathlib import Path
from urllib.parse import quote, urlsplit


def unfinished_here(database):
    if not database.exists():
        return 0
    with sqlite3.connect(f"file:{quote(str(database))}?mode=ro", uri=True) as c:
        return c.execute("SELECT count(*) FROM campaigns WHERE status NOT IN ('stopped','completed')").fetchone()[0]


def configure(base, this_mac, data_dir):
    url = urlsplit(base)
    host = url.hostname or ""
    if (url.scheme != "https" or url.username or url.password or url.path not in ("", "/")
            or url.query or url.fragment or ".." in host
            or not re.fullmatch(r"[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?\.[a-z]{2,}", host)):
        raise ValueError("Use an https address with a host name, an optional port and no path")
    origin = f"https://{host}" + (f":{url.port}" if url.port else "")
    unfinished = 0 if this_mac else unfinished_here(data_dir / "cxmail.db")
    if unfinished:
        raise ValueError(f"This Mac has {unfinished} unfinished campaign(s). They would keep sending while its "
                         "Campaigns screen shows the other Mac's. Stop or delete them in CXMail first")
    target = data_dir / "campaign-host.json"
    pending = target.with_suffix(".json.tmp")
    pending.write_text(json.dumps({"base_url": origin, "this_mac": this_mac}) + "\n")
    pending.replace(target)
    print("Campaigns run on " + ("this Mac" if this_mac else host.split(".")[0]))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("base_url")
    parser.add_argument("--this-mac", action="store_true", help="This Mac runs the campaigns")
    parser.add_argument("--data-dir", type=Path, default=Path.home() / "Library/Application Support/com.cxmail.app")
    args = parser.parse_args()
    configure(args.base_url, args.this_mac, args.data_dir)
