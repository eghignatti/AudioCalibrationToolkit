#!/bin/bash
# PipeWire privato ucciso mentre servizio, engine e misura girano: devono uscire tutti con un errore
D=$(cd "$(dirname "$0")" && pwd); BIN=${ACT_BIN:?avviala con prove/tutte.sh}
W=$D/dati; mkdir -p $W/config/uscite $W/run
export PIPEWIRE_RUNTIME_DIR=$D/run XDG_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-test ACT_CONFIG=$W/config ACT_RUN=$W/run
wait_for() { for i in $(seq ${2:-50}); do eval "$1" >/dev/null 2>&1 && return 0; sleep 0.1; done; return 1; }
cp $D/profilo.json $W/config/uscite/test_out.json
pipewire -c $D/test.conf > $D/daemon.log 2>&1 & PD=$!
wait_for "[ -S $D/run/act-test ]"
$BIN/act-engine serve > $D/serve.log 2>&1 & PS=$!
wait_for "grep -q collegato $D/serve.log"
$BIN/act-engine measure --out test_out --channels FL,FR --in test_out --in-port FL --save $D/m > $D/m.log 2>&1 & PM=$!
sleep 2; F=$(pgrep -P $PS); echo "engine figlio: ${F:+presente}"
kill -9 $PD
for x in "servizio $PS" "misura $PM"; do set -- $x; timeout 10 tail --pid=$2 -f /dev/null || echo "$1 ancora acceso dopo 10 s"; wait $2; echo "$1 esce con $?"; done
[ -n "$F" ] && kill -0 $F 2>/dev/null && echo "FIGLIO RIMASTO" || echo "nessun figlio rimasto"
echo "--- servizio"; tail -5 $D/serve.log; echo "--- misura"; tail -2 $D/m.log
