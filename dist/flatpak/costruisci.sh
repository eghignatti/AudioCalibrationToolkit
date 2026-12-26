#!/bin/sh
# Costruisce il Flatpak: ACT.flatpak in ${ACT_OUT:-target/flatpak}. Con --install lo installa per l'utente.
# Serve: flatpak install --user flathub org.flatpak.Builder org.freedesktop.Sdk//26.08 \
#   org.freedesktop.Sdk.Extension.rust-stable//26.08 org.freedesktop.Sdk.Extension.llvm22//26.08
set -eu
R=$(cd "$(dirname "$0")/../.." && pwd)
ID=io.github.eghignatti.AudioCalibrationToolkit
O=${ACT_OUT:-$R/target/flatpak}
mkdir -p "$O"
cd "$O"
python3 "$R/dist/flatpak/dipendenze.py"
flatpak run --filesystem="$R" --filesystem="$O" org.flatpak.Builder --user --force-clean --disable-rofiles-fuse \
  --state-dir="$O/stato" --repo="$O/repo" "$O/build" "$R/dist/flatpak/$ID.yml"
flatpak build-bundle "$O/repo" "$O/ACT.flatpak" $ID --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo
[ "${1:-}" != --install ] || flatpak install --user -y --noninteractive --reinstall "$O/ACT.flatpak"
echo "pronto: $O/ACT.flatpak"
