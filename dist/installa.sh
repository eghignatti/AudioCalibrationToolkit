#!/bin/sh
# Mette i file di ACT sotto una cartella: usato dal Flatpak, dal pacchetto Arch e da install.sh.
#   dist/installa.sh PROGRAMMI PREFISSO [DESTDIR]
# PROGRAMMI: cartella con act-audio e act-engine già compilati.
set -eu
B=$1 P=$2 D=${3:-}$2
S=$(cd "$(dirname "$0")" && pwd)
ID=io.github.eghignatti.AudioCalibrationToolkit
install -Dm755 "$B/act-audio" "$D/bin/act-audio"
install -Dm755 "$B/act-engine" "$D/bin/act-engine"
install -Dm644 "$S/comune/$ID.desktop" "$D/share/applications/$ID.desktop"
install -Dm644 "$S/comune/$ID.svg" "$D/share/icons/hicolor/scalable/apps/$ID.svg"
install -Dm644 "$S/comune/$ID.metainfo.xml" "$D/share/metainfo/$ID.metainfo.xml"
install -Dm644 "$S/../COPYING" "$D/share/licenses/audio-calibration-toolkit/COPYING"
install -Dm644 "$S/../LICENSES/drizza-MIT.txt" "$D/share/licenses/audio-calibration-toolkit/drizza-MIT.txt"
