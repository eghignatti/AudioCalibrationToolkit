#!/bin/bash
# servizio con --retry: parte prima di PipeWire, chiusura chiesta con il file, EasyEffects segnalato,
# secondo ACT (stato separato, come Flatpak + pacchetto) che non raddoppia l'uscita
D=$(cd "$(dirname "$0")" && pwd)
BIN=${ACT_BIN:?avviala con prove/tutte.sh}
W=$D/run/ferma; rm -rf $W; mkdir -p $W/config/uscite $W/run $W/run2
export PIPEWIRE_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-serve ACT_CONFIG=$W/config
wait_for() { for i in $(seq ${2:-50}); do eval "$1" >/dev/null 2>&1 && return 0; sleep 0.1; done; echo "SCADUTO: $1"; return 1; }
conta() { pw-cli ls Node 2>/dev/null | grep -c "node.name = \"$1\""; }
cp $D/profilo.json $W/config/uscite/test_out.json
ACT_RUN=$W/run $BIN/act-engine serve --retry > $W/a.log 2>&1 & A=$!
sleep 1; kill -0 $A && echo "1) senza PipeWire: acceso, aspetta"
XDG_RUNTIME_DIR=$D/run pipewire -c $D/serve.conf > $W/demone.log 2>&1 & PD=$!
wait_for '[ "$(conta act_test_out_sink)" = 1 ]' 60 && echo "2) PipeWire arrivato: uscita ACT presente"
ACT_RUN=$W/run2 $BIN/act-engine serve --retry > $W/b.log 2>&1 & B=$!
sleep 3; echo "3) secondo ACT: uscite act_test_out_sink = $(conta act_test_out_sink) (deve essere 1)"
mkfifo $W/fx; pw-cli < $W/fx >/dev/null 2>&1 & FX=$!; exec 9> $W/fx
echo 'create-node adapter { factory.name = support.null-audio-sink node.name = easyeffects_sink media.class = Audio/Sink audio.position = [ FL FR ] object.linger = false }' >&9
wait_for 'grep -q "\"easyeffects\":true" $W/run/servizio.json'; echo "4) EasyEffects acceso: $(cat $W/run/servizio.json)"
exec 9>&-; kill $FX; wait $FX 2>/dev/null
wait_for 'grep -q "\"easyeffects\":false" $W/run/servizio.json'; echo "   EasyEffects chiuso: $(cat $W/run/servizio.json)"
touch $W/run/servizio.ferma; wait $A; echo "5) chiuso con il file: esce $?, richiesta rimasta: $(ls $W/run | tr '\n' ' ')"
wait_for '[ "$(conta act_test_out_sink)" = 1 ]' 60 && echo "6) il secondo ACT prende l'uscita"
kill $PD; wait $PD 2>/dev/null; sleep 1; kill -0 $B && echo "7) PipeWire caduto: il secondo riprova"
touch $W/run2/servizio.ferma; wait $B; echo "8) chiuso mentre riprova: esce $?"
ACT_RUN=$W/run $BIN/act-engine serve --retry > $W/c.log 2>&1 & C=$!; sleep 1; kill -TERM $C; wait $C; echo "9) SIGTERM mentre riprova: esce $?"
echo "--- a"; cat $W/a.log; echo "--- b"; cat $W/b.log
