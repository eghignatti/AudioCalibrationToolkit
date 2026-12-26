#!/bin/bash
# prova del controllo del volume: misura il sink di ACT, poi cambia il volume del sink durante
# una seconda misura (deve fermarsi), poi misura a volume diverso (deve riportarlo e salvarlo)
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
ID=$(timeout 2 pw-cli ls Node | awk '/^\tid/{id=$2} /node.name = "act_test_out_sink"/{print id}' | tr -d ,)
ID2=$(timeout 2 pw-cli ls Node | awk '/^\tid/{id=$2} /node.name = "test_out"/{print id}' | tr -d ,)
echo "nodo del sink: $ID"
rm -rf $D/vol
M="$BIN/act-engine measure --out act_test_out_sink --channels FL,FR --in test_out --in-port FL --level -20"
echo "=== 1: volume pieno, 2 punti, pausa 1 s; fra i due punti il volume scende a 50 %"
( sleep 11; timeout 2 pw-cli s $ID Props '{ channelVolumes: [ 0.125, 0.125 ] }' >/dev/null ) &
timeout 60 $M --points 2 --pause 3 --save $D/vol/sess 2>&1 | grep -v "^sweep"
echo "=== 2: il volume cambia durante gli sweep (deve fermarsi)"
( sleep 3; timeout 2 pw-cli s $ID2 Props '{ channelVolumes: [ 0.5, 0.5 ] }' >/dev/null ) &
timeout 30 $M --save $D/vol/cambio 2>&1 | grep -v "^sweep"; echo "uscita: $?"
echo "=== punto.json"
python3 -c "
import json
for k in (1,2):
    d=json.load(open('$D/vol/sess/p%d/punto.json'%k)); print(k, d.get('volume_uscita_db'), d.get('uscita_muta'), [round(c['mag'][300],2) for c in d['canali']])"
echo "=== calibrate (deve compensare il punto 2)"
timeout 30 $BIN/act-engine calibrate --points $D/vol/sess 2>&1 | grep -i "volume\|punto" | head
kill -TERM $PE; wait $PE
kill $PD; wait $PD 2>/dev/null
