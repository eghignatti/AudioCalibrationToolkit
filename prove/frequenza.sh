#!/bin/bash
# engine e misura alla frequenza RATE del grafo (PipeWire privato), partendo da 48 kHz e cambiando a
# caldo; poi la frequenza cambia ancora mentre suona un tono: si contano scalini e buchi
D=$(cd "$(dirname "$0")" && pwd)
BIN=${ACT_BIN:?avviala con prove/tutte.sh}; RATE=${RATE:-96000}
export PIPEWIRE_RUNTIME_DIR=$D/run XDG_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-test
wait_for() { for i in $(seq ${2:-50}); do eval "$1" >/dev/null 2>&1 && return 0; sleep 0.1; done; return 1; }
sed 's/allowed-rates = .*/allowed-rates = [ 44100 48000 88200 96000 192000 ]/' $D/test.conf > $D/rate.conf
force() { pw-metadata -n settings 0 clock.force-rate $1 >/dev/null; }
pipewire -c $D/rate.conf > $D/daemon.log 2>&1 & PD=$!
wait_for "[ -S $D/run/act-test ]"
python3 $D/frequenza.py profilo $D/eq-fir.json
$BIN/act-engine --target test_out --profile $D/eq-fir.json --headroom 0 --no-limiter > $D/engine.log 2>&1 & PE=$!
wait_for "timeout 2 pw-link -l | grep -q act_test_out_filter"
force $RATE; sleep 0.5
$BIN/act-engine measure --out act_test_out_sink --channels FL,FR --in test_out --in-port FL --level -20 --save $D/mfl 2>&1 | grep -E "misura|arrivo|attenzione|Hz:"
$BIN/act-engine measure --out act_test_out_sink --channels FR --in test_out --in-port FR --level -20 --save $D/mfr 2>&1 | grep -E "arrivo|attenzione"
python3 $D/frequenza.py confronta $D/mfl/FL.txt $D/mfr/FR.txt $D/mfl/punto.json $D/mfr/punto.json
if [ -n "$NOISE" ]; then $BIN/act-engine measure --out act_test_out_sink --channels FL --in test_out --in-port FL --level -20 --noise 5 --save $D/mn 2>&1 | grep -E "misura|FL|attenzione"; python3 $D/frequenza.py confronta $D/mn/FL.txt; fi
force 48000; sleep 0.4
kill -TERM $PE; wait $PE; echo "engine: $?"; cat $D/engine.log
kill $PD; wait $PD 2>/dev/null
