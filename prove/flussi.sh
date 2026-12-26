#!/bin/bash
# servizio come EasyEffects con WirePlumber privato: la predefinita resta il dispositivo vero, il flusso
# di un'applicazione va sull'uscita ACT del dispositivo predefinito e la segue; spostato a mano resta lì
D=$(cd "$(dirname "$0")" && pwd)
BIN=${ACT_BIN:?avviala con prove/tutte.sh}
W=$D/dati
rm -rf $W; mkdir -p $W/config/uscite $W/run $W/xdg/state $W/xdg/config
export PIPEWIRE_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-serve ACT_CONFIG=$W/config ACT_RUN=$W/run
wait_for() { for i in $(seq ${2:-50}); do eval "$1" >/dev/null 2>&1 && return 0; sleep 0.1; done; return 1; }
XDG_RUNTIME_DIR=$D/run pipewire -c $D/serve-lb.conf > $D/daemon-serve.log 2>&1 &
PD=$!
wait_for "[ -S $D/run/act-serve ]" || echo "demone non partito"
# niente schede, Bluetooth e telecamere vere nel WirePlumber di prova
mkdir -p $W/xdg/config/wireplumber/wireplumber.conf.d
echo 'wireplumber.profiles = { main = { hardware.audio = disabled, hardware.bluetooth = disabled, hardware.video-capture = disabled } }' > $W/xdg/config/wireplumber/wireplumber.conf.d/prova.conf
XDG_STATE_HOME=$W/xdg/state XDG_CONFIG_HOME=$W/xdg/config DBUS_SESSION_BUS_ADDRESS=disabled: \
  WIREPLUMBER_DEBUG="${WPDBG:-2}" wireplumber > $W/wp.log 2>&1 &
WP=$!
sleep 2
eff() { pw-metadata -n default 0 default.audio.sink 2>/dev/null | grep -o '"name":"[^"]*"' | cut -d'"' -f4; }
setdef() { pw-metadata -n default 0 default.configured.audio.sink "{\"name\":\"$1\"}" Spa:String:JSON >/dev/null; }
dove() { pw-link -l 2>/dev/null | grep -A1 "^musica:output_FL" | tail -1 | sed 's/.*-> *//;s/:.*//' | tr -d ' |'; }
setdef test_out; wait_for '[ "$(eff)" = test_out ]' 50 || { echo "PROVA NULLA: WirePlumber di prova non pronto"; kill $WP $PD; exit 3; }
pw-cat -p --media-type Audio -P '{ node.name = musica }' $D/silenzio.wav &
PC=$!
sleep 1
echo "0) senza servizio: predefinita $(eff), musica → $(dove)"
P=$D/profilo.json
cp $P $W/config/uscite/test_out.json; cp $P $W/config/uscite/test_cuffie.json
$BIN/act-engine serve > $W/serve.log 2>&1 &
PS=$!
wait_for '[ "$(dove)" = act_test_out_sink ]' 60
echo "1) servizio: predefinita $(eff), musica → $(dove)"
lb() { pw-link -l 2>/dev/null | grep -A1 "^playback.$1:output_FL" | tail -1 | sed 's/.*-> *//;s/:.*//' | tr -d ' |'; }
echo "   loopback: playback.test_out → $(lb test_out), playback.test_cuffie → $(lb test_cuffie) (devono restare dev_out, dev_cuffie)"
pw-cat -p --target test_cuffie --media-type Audio -P '{ node.name = gioco }' $D/silenzio.wav &
PG=$!
gioco() { pw-link -l 2>/dev/null | grep -A1 "^gioco:output_FL" | tail -1 | sed 's/.*-> *//;s/:.*//' | tr -d ' |'; }
wait_for '[ "$(gioco)" = act_test_cuffie_sink ]' 60
echo "   applicazione che si sceglie le cuffie: gioco → $(gioco)"
setdef test_cuffie
wait_for '[ "$(dove)" = act_test_cuffie_sink ]' 60
echo "2) cuffie scelte: predefinita $(eff), musica → $(dove)"
setdef act_test_out_sink
wait_for '[ "$(eff)" = test_out ]' 60
echo "3) scelta l'uscita ACT delle casse: predefinita $(eff), musica → $(dove)"
ID=$(pw-cli ls Node 2>/dev/null | grep -B5 'node.name = "musica"' | grep -o 'id [0-9]*' | head -1 | cut -d' ' -f2)
CS=$(pw-dump 2>/dev/null | python3 -c "import json,sys;print([o['info']['props']['object.serial'] for o in json.load(sys.stdin) if o.get('type','').endswith('Node') and o['info']['props'].get('node.name')=='test_cuffie'][0])")
pw-metadata -n default $ID target.object "$CS" Spa:Id >/dev/null
wait_for '[ "$(dove)" = act_test_cuffie_sink ]' 60
echo "4) musica spostata a mano sulle cuffie (vere): predefinita $(eff), musica → $(dove)"
setdef test_out; sleep 1.5
echo "5) casse scelte: predefinita $(eff), musica → $(dove) (resta sulle cuffie scelte a mano)"
rm $W/config/uscite/test_cuffie.json
wait_for '[ "$(dove)" = test_cuffie ]' 60
echo "6) profilo delle cuffie tolto: musica → $(dove)"
# un altro programma di effetti (come EasyEffects) prende il flusso e poi si chiude
mkfifo $W/fx; pw-cli < $W/fx >/dev/null 2>&1 & FX=$!
exec 9> $W/fx
echo 'create-node adapter { factory.name = support.null-audio-sink node.name = effetti_altrui media.class = Audio/Sink audio.position = [ FL FR ] object.linger = false }' >&9
nodo() { pw-dump 2>/dev/null | python3 -c "import json,sys;print([o['info']['props']['object.serial'] for o in json.load(sys.stdin) if o.get('type','').endswith('Node') and o['info']['props'].get('node.name')=='effetti_altrui'][0])"; }
wait_for nodo 50; pw-metadata -n default $ID target.object "$(nodo)" Spa:Id >/dev/null
wait_for '[ "$(dove)" = effetti_altrui ]' 60; sleep 1
echo "6b) preso da un altro programma di effetti: musica → $(dove) (resta lì)"
exec 9>&-; kill $FX; wait $FX 2>/dev/null
wait_for '[ "$(dove)" = act_test_out_sink ]' 60
echo "6c) programma di effetti chiuso: musica → $(dove) (deve tornare su act_test_out_sink)"
kill -TERM $PS; wait $PS
sleep 1
echo "7) servizio fermato: predefinita $(eff), musica → $(dove), destinazione $(pw-metadata -n default $ID target.object 2>/dev/null | grep -o "value:'[^']*'")"
echo "   loopback alla fine: $(lb test_out), $(lb test_cuffie); gioco → $(gioco)"
kill $PC $PG 2>/dev/null; wait $PC $PG 2>/dev/null
echo "--- registro del servizio"; grep -v "profilo:\|pronto\|collegato" $W/serve.log
kill $WP; wait $WP 2>/dev/null
kill $PD; wait $PD 2>/dev/null
