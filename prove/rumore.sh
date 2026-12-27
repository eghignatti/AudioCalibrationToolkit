#!/bin/bash
# prova di `act-engine measure --noise` su un PipeWire privato: misura il sink di ACT (PEQ di
# peq.txt) con il monitor dell'uscita finta come "microfono"; confronta con la PEQ prevista
D=$(cd "$(dirname "$0")" && pwd)
# 12 s: il seme del rumore cambia ogni volta, e con 6 s una prova su 75 supera la soglia per caso
BIN=${ACT_BIN:?avviala con prove/tutte.sh}
export PIPEWIRE_RUNTIME_DIR=$D/run XDG_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-test
wait_for() { for i in $(seq 50); do eval "$1" >/dev/null 2>&1 && return 0; read -t 0.1 <> <(:) ; done; return 1; }
pipewire -c $D/test.conf > $D/daemon.log 2>&1 &
PD=$!
wait_for "[ -S $D/run/act-test ]" || echo "demone non partito"
$BIN/act-engine --target test_out --peq $D/peq.txt --headroom 0 --no-limiter > $D/engine.log 2>&1 &
PE=$!
wait_for "timeout 2 pw-link -l | grep -q act_test_out_filter" || echo "collegamenti non fatti"
rm -rf $D/noise
echo "=== rumore: FL e FR, 12 s ciascuno, microfono = monitor FL (FR senza segnale)"
timeout 60 $BIN/act-engine measure --out act_test_out_sink --channels FL,FR --in test_out --in-port FL --level -20 --noise 12 --save $D/noise
echo "=== collegamenti rimasti"; timeout 2 pw-link -l | grep -c act_measure
kill -TERM $PE; wait $PE
kill $PD; wait $PD 2>/dev/null
echo "=== confronto con la PEQ prevista"; python3 $D/confronta-peq.py $D/noise/FL.txt
