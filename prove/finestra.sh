#!/bin/bash
# prova della GUI a progetti su un PipeWire privato: misura del punto 1 in un progetto, salvataggio,
# riapertura, calcolo, engine con passaggio a B (senza correzione)
D=$(cd "$(dirname "$0")" && pwd)
BIN=${ACT_BIN:?avviala con prove/tutte.sh}
G=$D/gui
export PIPEWIRE_RUNTIME_DIR=$D/run PIPEWIRE_REMOTE=act-test ACT_CONFIG=$G/config ACT_WORK=$G/lavoro
export ACT_RUN=$G/run; rm -rf $ACT_RUN; mkdir -p $ACT_RUN
wait_for() { for i in $(seq ${2:-50}); do eval "$1" >/dev/null 2>&1 && return 0; sleep 0.1; done; return 1; }
XDG_RUNTIME_DIR=$D/run pipewire -c $D/test.conf > $D/daemon.log 2>&1 &
PD=$!
wait_for "[ -S $D/run/act-test ]" || echo "demone non partito"
# progetto vuoto con l'impianto finto
rm -f $G/pw-vuoto.actk $G/pw-misura.actk $G/pw-engine.actk
python3 - "$G/pw-vuoto.actk" <<'PY'
import json, sys, zipfile
m = {"formato": "audio-calibration-toolkit/progetto", "versione": 1,
     "impianto": {"uscita": "test_out", "canali": ["FL", "FR"], "ingresso": "test_out", "porta": "FL",
                  "livello": -20, "punti": 2, "pausa": 0, "calibrazione": ""},
     "varianti": [{"id": "v1", "nome": "Piatta", "scelte": {"curva": "flat"}}], "variante": "v1"}
with zipfile.ZipFile(sys.argv[1], "w") as z:
    z.writestr("progetto.json", json.dumps(m))
PY
# 1) misura del punto 1 e salvataggio
ACT_SHOT=$G/pw-misura.ppm ACT_SHOT_PROJECT=$G/pw-vuoto.actk ACT_SHOT_TAB=misura ACT_SHOT_DO=misura \
  ACT_SHOT_SAVE=$G/pw-misura.actk timeout 60 $BIN/act-audio > $G/gui1.log 2>&1
echo "misura salvata: $(python3 -c "import zipfile; print(sorted(n for n in zipfile.ZipFile('$G/pw-misura.actk').namelist() if n.startswith('p1/')))")"
# 2) riapertura, calcolo, engine, B = senza correzione, salvataggio
ACT_SHOT=$G/pw-engine.ppm ACT_SHOT_PROJECT=$G/pw-misura.actk ACT_SHOT_TAB=ascolto ACT_SHOT_DO=engine ACT_SHOT_CALC=1 \
  ACT_SHOT_SAVE=$G/pw-engine.actk timeout 120 $BIN/act-audio > $G/gui2.log 2>&1 &
PG=$!
wait_for "timeout 2 pw-cli ls Node | grep -q act_test_out_sink" 150
echo "nodi con la GUI aperta: $(timeout 3 pw-cli ls Node 2>/dev/null | grep -o 'act_[a-z_]*' | sort -u | tr '\n' ' ')"
wait $PG
python3 - "$G/pw-engine.actk" "$G/config/uscite/test_out.json" <<'PY'
import sys, zipfile
z = zipfile.ZipFile(sys.argv[1])
import json
attivo = json.load(open(sys.argv[2])); prof = json.loads(z.read("varianti/v1/profilo.json"))
f = lambda p: [u["filtri"] for u in p["uscite"]]
print("attivo = filtri di v1?", f(attivo) == f(prof), [len(x) for x in f(prof)])
PY
echo "nodi dopo la chiusura: $(timeout 3 pw-cli ls Node 2>/dev/null | grep -c 'act_')"
echo "copie di lavoro rimaste: $(ls $G/lavoro 2>/dev/null | wc -l)"
kill $PD; wait $PD 2>/dev/null
