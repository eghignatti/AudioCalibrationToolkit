#!/bin/bash
# prova del servizio (act-engine serve) su un PipeWire privato con due uscite finte e la metadata
# "default": avvio, predefinita ferma sul dispositivo vero, uscita aggiunta, engine caduto e
# riavviato, profilo tolto , chiusura (predefinita rimessa, niente resta)
D=$(cd "$(dirname "$0")" && pwd)
BIN=${ACT_BIN:?avviala con prove/tutte.sh}
W=$D/dati
rm -rf $W; mkdir -p $W/config/uscite $W/run
export PIPEWIRE_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-serve ACT_CONFIG=$W/config ACT_RUN=$W/run
wait_for() { for i in $(seq ${2:-50}); do eval "$1" >/dev/null 2>&1 && return 0; sleep 0.1; done; return 1; }
XDG_RUNTIME_DIR=$D/run pipewire -c $D/serve.conf > $D/daemon-serve.log 2>&1 &
PD=$!
wait_for "[ -S $D/run/act-serve ]" || echo "demone non partito"
default() { pw-metadata -n default 0 default.configured.audio.sink 2>/dev/null | grep -o 'value:.[^ ]*' | grep -o '"name":"[^"]*"' | cut -d'"' -f4; }
set_default() { pw-metadata -n default 0 default.configured.audio.sink "{\"name\":\"$1\"}" Spa:String:JSON >/dev/null; }
nodes() { pw-cli ls Node 2>/dev/null | grep -o 'node.name = "[^"]*"' | cut -d'"' -f2 | grep '^act_' | sort | tr '\n' ' '; }
P=$D/profilo.json
cp $P $W/config/uscite/test_out.json
set_default test_out
cp $BIN/act-engine $W/act-engine; $W/act-engine serve > $W/serve.log 2>&1 &
PS=$!
wait_for '[[ "$(nodes)" == *act_test_out_sink* ]]' 80
echo "1) avvio: nodi [$(nodes)] predefinita $(default) stato $(cat $W/run/servizio.json)"
cp $P $W/config/uscite/test_cuffie.json
printf '{"uscita":"test_cuffie"}' > $W/config/uscite/test_cuffie.info
wait_for '[[ "$(nodes)" == *act_test_cuffie_sink* ]]' 80
set_default test_cuffie
sleep 1
echo "2) cuffie aggiunte e scelte: nodi [$(nodes)] predefinita $(default)"
# programma sostituito mentre il servizio gira (aggiornamento): deve ripartire lo stesso
cp $BIN/act-engine $W/nuovo; mv $W/nuovo $W/act-engine; echo "   programma del servizio: $(readlink /proc/$PS/exe | sed "s#.*/##")"
pkill -P $PS -f -- "--target test_cuffie" ; sleep 0.5
echo "3) engine delle cuffie ucciso: nodi [$(nodes)]"
wait_for '[[ "$(nodes)" == *act_test_cuffie_sink* ]]' 80
echo "   dopo il riavvio: nodi [$(nodes)]"
rm $W/config/uscite/test_cuffie.json
wait_for '[[ "$(nodes)" != *act_test_cuffie* ]]' 80
echo "4) profilo delle cuffie tolto: nodi [$(nodes)] predefinita $(default)"
set_default test_out
sleep 1
echo "5) casse scelte: predefinita $(default)"
echo "   secondo servizio: $($BIN/act-engine serve 2>&1 | head -1)"
kill -TERM $PS; wait $PS
echo "6) servizio fermato: nodi [$(nodes)] predefinita $(default) stato $(ls $W/run)"
echo "--- registro del servizio"; cat $W/serve.log
kill $PD; wait $PD 2>/dev/null
