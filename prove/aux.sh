#!/bin/bash
# scheda «Pro Audio» finta (canali AUX0 AUX1), senza gestore di sessione: predefiniti, misura, calcolo, engine
D=$(cd "$(dirname "$0")" && pwd); BIN=${ACT_BIN:?avviala con prove/tutte.sh}
export PIPEWIRE_RUNTIME_DIR=$D/run XDG_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-test
wait_for() { for i in $(seq ${2:-50}); do eval "$1" >/dev/null 2>&1 && return 0; sleep 0.1; done; return 1; }
python3 - $D <<'P'
import sys,re; d=sys.argv[1]; t=open(d+'/test.conf').read()
i=t.index("    { factory = adapter"); a=t[i:t.rindex("]")]
b=a.replace("test_out","scheda_aux").replace("[ FL FR ]","[ AUX0 AUX1 ]").replace("media.class = Audio/Sink","media.class = Audio/Sink\n            priority.session = 2000")
c=a.replace("test_out","mic_aux").replace("media.class = Audio/Sink","media.class = Audio/Source/Virtual").replace("[ FL FR ]","[ AUX0 ]").replace("monitor = true ","")
open(d+'/aux.conf','w').write(t[:t.rindex("]")].replace('context.objects = [','context.objects = [\n    { factory = metadata args = { metadata.name = default } }')+b+c+"]\n")
P
pipewire -c $D/aux.conf > $D/daemon.log 2>&1 & PD=$!
wait_for "[ -S $D/run/act-test ]"; sleep 0.5
dev() { $BIN/act-engine devices --json | python3 -c 'import sys,json; v=json.load(sys.stdin); print("uscita",v["uscita"],"ingresso",v["ingresso"],[(n["nome"],[p["canale"] for p in n["porte"] if not p["uscita"]]) for n in v["nodi"]])'; }
echo "1) senza predefiniti: $(dev)"
pw-metadata -n default 0 default.audio.sink '{"name":"test_out"}' Spa:String:JSON >/dev/null
echo "2) predefinita test_out: $(dev)"
pw-metadata -n default 0 default.audio.sink '{"name":"act_scheda_aux_sink"}' Spa:String:JSON >/dev/null
echo "3) predefinita = uscita ACT di scheda_aux: $(dev)"
echo "4) misura senza --out e --channels, microfono = monitor AUX0, poi AUX1"
for k in 1 2; do $BIN/act-engine measure --in scheda_aux --in-port AUX0 --level -20 --points $k --only $k --save $D/s 2>&1 | grep -vE "^sweep|finestra|sposta"; done
$BIN/act-engine calibrate --points $D/s --profile $D/s.json --mic-cal 2>&1 | head -20
python3 -c "import json;print('uscite nel profilo',[u['nome'] for u in json.load(open('$D/s.json'))['uscite']])"
echo "5) engine senza --target e --channels"
$BIN/act-engine --profile $D/s.json > $D/engine.log 2>&1 & PE=$!
wait_for "grep -q collegato $D/engine.log"; pw-link -l | grep -A1 "act_scheda_aux_filter:out"
kill $PE; wait $PE; cat $D/engine.log
kill $PD; wait $PD 2>/dev/null
