#!/bin/sh
# Crea l'archivio da distribuire:  dist/archivio/crea.sh PROGRAMMI [CARTELLA]
# PROGRAMMI: cartella con act-audio e act-engine. Per girare anche altrove vanno compilati su un
# sistema con una glibc non più nuova di quella di destinazione.
set -eu
R=$(cd "$(dirname "$0")/../.." && pwd)
B=$(cd "$1" && pwd) O=${2:-$R/target}
V=$(sed -n 's/^version = "\(.*\)"/\1/p' "$R/Cargo.toml")
N=audio-calibration-toolkit-$V-$(uname -m)
T=$(mktemp -d "$O/archivio.XXXXXX"); trap 'rm -rf "$T"' EXIT
mkdir -p "$T/$N/bin" "$T/$N/dist" "$T/$N/docs"
cp "$B/act-audio" "$B/act-engine" "$T/$N/bin/"
cp -r "$R/dist/comune" "$R/dist/systemd" "$R/dist/udev" "$R/dist/installa.sh" "$T/$N/dist/"
cp -r "$R/COPYING" "$R/LICENSES" "$R/dist/archivio/install.sh" "$T/$N/"
cp "$R/docs/uso.md" "$R/docs/usage.md" "$T/$N/docs/"
tar -C "$T" --owner=0 --group=0 --sort=name -czf "$O/$N.tar.gz" "$N"
echo "$O/$N.tar.gz"
echo "glibc minima: $(objdump -T "$B/act-audio" "$B/act-engine" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)"
