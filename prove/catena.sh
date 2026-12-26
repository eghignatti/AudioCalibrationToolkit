#!/bin/bash
# prova completa di act-engine su un PipeWire privato (nessun effetto sul PipeWire di sistema)
D=$(cd "$(dirname "$0")" && pwd)
BIN=${ACT_BIN:?avviala con prove/tutte.sh}
export PIPEWIRE_RUNTIME_DIR=$D/run XDG_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-test
wait_for() { for i in $(seq 50); do eval "$1" >/dev/null 2>&1 && return 0; read -t 0.1 < <(:) ; read -t 0.1 <> <(:) ; done; return 1; }
pipewire -c $D/test.conf > $D/daemon.log 2>&1 &
PD=$!
wait_for "[ -S $D/run/act-test ]" || echo "demone non partito"
cp $D/peq.txt $D/run/peq.txt
$BIN/act-engine --target test_out --peq $D/run/peq.txt ${ENGINE_ARGS---headroom 0 --no-limiter} > $D/engine.log 2>&1 &
PE=$!
wait_for "timeout 2 pw-link -l | grep -q act_test_out_filter" || echo "collegamenti non fatti"
rm -f $D/out.wav
timeout 20 pw-cat --record --format f32 --rate 48000 --channels 2 -P '{ node.name = act_rec node.autoconnect = false adapter.auto-port-config = { mode = dsp monitor = false position = preserve } }' $D/out.wav 2>$D/rec.log &
PR=$!
wait_for "timeout 2 pw-link -i | grep -q act_rec:input_FL"
timeout 2 pw-link test_out:monitor_FL act_rec:input_FL
timeout 2 pw-link test_out:monitor_FR act_rec:input_FR
timeout 20 pw-cat --playback -P '{ node.name = act_play node.autoconnect = false adapter.auto-port-config = { mode = dsp monitor = false position = preserve } }' $D/in.wav 2>$D/play.log &
PP=$!
wait_for "timeout 2 pw-link -o | grep -q act_play:output_FL"
timeout 2 pw-link act_play:output_FL act_test_out_sink:playback_FL
timeout 2 pw-link act_play:output_FR act_test_out_sink:playback_FR
echo "--- collegamenti"; timeout 2 pw-link -l
if [ -n "$RELOAD" ]; then for i in $(seq 15); do read -t 0.1 <> <(:); done; sed -i "s/Gain -8.0/Gain -2.0/" $D/run/peq.txt; fi
wait $PP
for i in $(seq 10); do read -t 0.1 <> <(:); done
kill -TERM $PR; wait $PR
kill -TERM $PE; wait $PE
kill $PD; wait $PD 2>/dev/null
echo "--- engine"; cat $D/engine.log
echo "--- demone"; tail -5 $D/daemon.log
ls -la $D/out.wav
echo "--- risposta misurata contro prevista"; cd $D && python3 confronta-catena.py
