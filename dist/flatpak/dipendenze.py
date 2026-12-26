#!/usr/bin/env python3
"""Scrive cargo-sources.json (dipendenze per la costruzione senza rete) da Cargo.lock.

Da rilanciare quando cambia Cargo.lock. Solo pacchetti di crates.io, senza dipendenze Python."""
import json, pathlib, sys, tomllib

here = pathlib.Path(__file__).resolve().parent
lock = tomllib.loads((here / "../../Cargo.lock").read_text())
out = []
for p in lock["package"]:
    src = p.get("source")
    if src is None:
        continue  # pacchetti del progetto
    if src != "registry+https://github.com/rust-lang/crates.io-index":
        sys.exit(f"{p['name']}: origine non gestita: {src}")
    name = f"{p['name']}-{p['version']}"
    dest = f"cargo/vendor/{name}"
    out.append({"type": "archive", "archive-type": "tar-gzip", "sha256": p["checksum"], "dest": dest,
                "url": f"https://static.crates.io/crates/{p['name']}/{name}.crate"})
    out.append({"type": "inline", "dest": dest, "dest-filename": ".cargo-checksum.json",
                "contents": json.dumps({"package": p["checksum"], "files": {}})})
out.append({"type": "inline", "dest": "cargo", "dest-filename": "config.toml",
            "contents": '[source.vendored-sources]\ndirectory = "cargo/vendor"\n\n'
                        '[source.crates-io]\nreplace-with = "vendored-sources"\n'})
(here / "cargo-sources.json").write_text(json.dumps(out, indent=1) + "\n")
print(f"{sum(s['type'] == 'archive' for s in out)} dipendenze")
