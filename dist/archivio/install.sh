#!/bin/sh
# Installa ACT dall'archivio, per l'utente (~/.local, senza root) o per tutti (/usr/local, con sudo).
#   ./install.sh              per l'utente
#   sudo ./install.sh --system   per tutti
#   ./install.sh --uninstall  (con --system se era per tutti): toglie il programma, non i tuoi profili
set -eu
S=$(cd "$(dirname "$0")" && pwd)
ID=io.github.eghignatti.AudioCalibrationToolkit
sys=0 rm=0
for a in "$@"; do case $a in
  --system) sys=1;; --uninstall) rm=1;;
  *) sed -n '2,5s/^# \{0,1\}//p' "$0"; [ "$a" = --help ] || [ "$a" = -h ]; exit;;
esac; done
if [ $sys = 1 ]; then
  [ "$(id -u)" = 0 ] || { echo "--system va lanciato con sudo" >&2; exit 1; }
  P=/usr/local U=/usr/local/lib/systemd/user
else
  [ "$(id -u)" != 0 ] || { echo "senza --system va lanciato dal tuo utente, non con sudo" >&2; exit 1; }
  P=$HOME/.local U=${XDG_DATA_HOME:-$HOME/.local/share}/systemd/user
fi
reload() { [ $sys = 1 ] || systemctl --user daemon-reload 2>/dev/null || true; }
if [ $rm = 1 ]; then
  [ $sys = 1 ] || systemctl --user disable --now act-engine 2>/dev/null || true
  rm -f "$P/bin/act-audio" "$P/bin/act-engine" "$U/act-engine.service" \
    "$P/share/applications/$ID.desktop" "$P/share/icons/hicolor/scalable/apps/$ID.svg" \
    "$P/share/metainfo/$ID.metainfo.xml" "$P/share/licenses/audio-calibration-toolkit/COPYING" \
    "$P/share/licenses/audio-calibration-toolkit/drizza-MIT.txt"
  rmdir "$P/share/licenses/audio-calibration-toolkit" 2>/dev/null || true
  reload
  echo "ACT tolto. Restano i tuoi profili in ~/.config/audio-calibration-toolkit"
  [ $sys = 0 ] || echo "Chi aveva la correzione accesa: systemctl --user disable act-engine"
  exit
fi
# il programma deve partire su questo sistema (glibc, libpipewire) prima di copiarlo
"$S/bin/act-engine" serve --help >/dev/null || { echo "act-engine non parte su questo sistema: servono PipeWire e una glibc recente" >&2; exit 1; }
"$S/dist/installa.sh" "$S/bin" "$P"
mkdir -p "$U"
sed "s#@BINDIR@#$P/bin#" "$S/dist/systemd/act-engine.service" > "$U/act-engine.service"
if [ $sys = 0 ]; then
  # percorso intero: ~/.local/bin può non essere nel PATH del menu
  sed -i "s#^Exec=act-audio#Exec=\"$P/bin/act-audio\"#" "$P/share/applications/$ID.desktop"
fi
reload
echo "ACT installato in $P. Lo trovi nel menu, o con: $P/bin/act-audio"
echo "DSP esterno del sub (facoltativo): sudo cp dist/udev/70-act-dsp-tracks.rules /etc/udev/rules.d/ e ricollega il DSP"
