#!/bin/bash
# prova di `act-engine measure` su un PipeWire privato: misura il sink di ACT (con la PEQ di
# peq.txt) usando come "microfono" il monitor dell'uscita finta test_out
D=$(cd "$(dirname "$0")" && pwd)
BIN=${ACT_BIN:?avviala con prove/tutte.sh}
export PIPEWIRE_RUNTIME_DIR=$D/run XDG_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-test
wait_for() { for i in $(seq 50); do eval "$1" >/dev/null 2>&1 && return 0; read -t 0.1 <> <(:) ; done; return 1; }
pipewire -c $D/test.conf > $D/daemon.log 2>&1 &
PD=$!
wait_for "[ -S $D/run/act-test ]" || echo "demone non partito"
$BIN/act-engine --target test_out --peq $D/peq.txt --headroom 0 --no-limiter > $D/engine.log 2>&1 &
PE=$!
wait_for "timeout 2 pw-link -l | grep -q act_test_out_filter" || echo "collegamenti non fatti"
rm -rf $D/meas $D/meas2
echo "=== misura 1: FL e FR, microfono = monitor FL (FR deve risultare senza segnale)"
timeout 30 $BIN/act-engine measure --out act_test_out_sink --channels FL,FR --in test_out --in-port FL --level -20 --save $D/meas ${MEAS_ARGS}
echo "=== misura 2: FR, microfono = monitor FR"
timeout 30 $BIN/act-engine measure --out act_test_out_sink --channels FR --in test_out --in-port FR --level -10 --save $D/meas2
echo "=== misura 3: nodo che non esiste"
timeout 30 $BIN/act-engine measure --out nessuno --channels FL --in test_out --in-port FL
echo "=== collegamenti rimasti"; timeout 2 pw-link -l | grep -c act_measure
kill -TERM $PE; wait $PE
kill $PD; wait $PD 2>/dev/null
echo "=== confronto con la PEQ prevista"; python3 $D/confronta-peq.py $D/meas/FL.txt $D/meas2/FR.txt
