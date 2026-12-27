#!/bin/bash
# Prove di act-engine e act-audio su PipeWire PRIVATI: il PipeWire del sistema non viene toccato.
#   cargo build --release && prove/tutte.sh            tutte, tranne la finestra
#   prove/tutte.sh misura flussi                       solo queste
#   prove/tutte.sh RATE=44100:frequenza                con una variabile davanti al nome
# Ogni prova gira in una copia in target/prove/<nome>; l'uscita è in uscita.txt.
# Alla fine c'è l'esito di ognuna (righe attese in attesi()); esce con 1 se una è diversa.
# ACT_BIN = cartella dei programmi (target/release), MAX = prove insieme (6), LIM = secondi per prova (55).
R=$(cd "$(dirname "$0")/.." && pwd); P=$R/prove; W=$R/target/prove
export ACT_LANG=it # le righe attese sono in italiano
export ACT_BIN=${ACT_BIN:-$R/target/release}
[ -x "$ACT_BIN/act-engine" ] || { echo "manca $ACT_BIN/act-engine: cargo build --release"; exit 2; }
for c in pipewire wireplumber pw-cat pw-cli pw-dump pw-link pw-metadata python3; do
  command -v $c >/dev/null || { echo "manca $c"; exit 2; }
done
python3 -c 'import numpy' || exit 2
mkdir -p $W/segnali; python3 $P/segnali.py $W/segnali
# processi rimasti di queste prove (riconosciuti dal loro PipeWire privato)
pulisci() {
  for p in $(pgrep -x "wireplumber|pw-cat|pipewire|act-engine|act-audio"); do
    tr '\0' '\n' < /proc/$p/environ 2>/dev/null | grep -q "^PIPEWIRE_RUNTIME_DIR=$W/" &&
      { echo "RIMASTO ACCESO, fermato: $p $(cat /proc/$p/comm)"; kill $p; }
  done
}
trap 'pulisci; exit 1' TERM INT
[ $# = 0 ] && set -- catena RELOAD=1:catena misura rumore volume servizio flussi ferma chiude frequenza RATE=44100:frequenza aux
# righe (espressioni regolari) che l'uscita di una prova deve contenere
attesi() {
  case $1 in
    catena*) echo 'confronto: ok'; echo '^chiuso'; [ $1 = catena ] || echo 'profilo ricaricato' ;;
    misura) printf '%s\n' 'FL.txt: ok' 'FR.txt: ok' '^FR: nessun segnale' '^nodi non trovati: nessuno' '^0$' ;;
    rumore) printf '%s\n' 'FL.txt: ok' '^FR: nessun segnale' '^0$' ;;
    volume) printf '%s\n' 'è cambiato durante la misura' 'punto 2: volume d.uscita diverso dal punto 1, compensato \(FL \+18.1' ;;
    servizio) printf '%s\n' '^1\).*act_test_out_sink' '^3\) .*nodi \[act_test_out_filter act_test_out_sink \]' \
      'dopo il riavvio.*act_test_cuffie_sink' '^4\) .*nodi \[act_test_out_filter act_test_out_sink \]' \
      'il servizio è già acceso' '^6\).*nodi \[\] predefinita test_out' ;;
    flussi) printf '%s\n' '^1\).*musica → act_test_out_sink' 'playback.test_out → dev_out, playback.test_cuffie → dev_cuffie' \
      '^2\).*→ act_test_cuffie_sink' '^3\) .*predefinita test_out, musica → act_test_out_sink' '^4\).*→ act_test_cuffie_sink' \
      '^5\).*→ act_test_cuffie_sink' '^6\).*→ test_cuffie' '^6b\).*→ effetti_altrui' '^6c\).*→ act_test_out_sink' \
      '^7\).*musica → test_out' 'alla fine: dev_out, dev_cuffie; gioco → test_cuffie' ;;
    ferma) printf '%s\n' '^1\)' '^2\)' '^3\).*= 1 ' '^4\).*true' 'chiuso: .*false' '^5\).*esce 0' '^6\)' '^7\)' '^8\)' '^9\)' ;;
    chiude) printf '%s\n' 'servizio esce con 1' 'misura esce con 1' 'nessun figlio rimasto' ;;
    frequenza*) printf '%s\n' 'FL.txt: ok' 'FR.txt: ok' '^engine: 0' 'frequenza del grafo 48000 Hz' ;;
    aux) printf '%s\n' '^1\).*uscita scheda_aux ingresso mic_aux' '^2\).*uscita test_out' '^3\).*uscita scheda_aux' \
      "\['AUX0', 'AUX1'\]$" 'collegato: act_scheda_aux_sink' ;;
    finestra) printf '%s\n' 'p1/punto.json' 'attivo = filtri di v1\? True' 'nodi dopo la chiusura: 0' 'copie di lavoro rimaste: 0' ;;
  esac
  echo '^\[esce 0,'
}
n=0; nomi=()
for a in "$@"; do
  s=${a##*:}; v=; [ "$s" != "$a" ] && v=${a%:*}
  [ -f $P/$s.sh ] || { echo "prova sconosciuta: $s"; exit 2; }
  k=$(echo "$s$v" | tr -c 'A-Za-z0-9\n' '_'); d=$W/$k; nomi+=($k)
  rm -rf $d; mkdir -p $d/run; cp $P/*.sh $P/*.py $P/*.conf $P/peq.txt $W/segnali/* $d/
  python3 $P/frequenza.py profilo $d/profilo.json
  ( cd $d; t=$(date +%s); env $(echo $v | tr ',' ' ') timeout -k 5 ${LIM:-55} bash ./$s.sh > uscita.txt 2>&1
    echo "[esce $?, $(( $(date +%s) - t )) s]" >> uscita.txt ) &
  n=$((n+1)); [ $((n % ${MAX:-6})) = 0 ] && wait
done
wait
for k in "${nomi[@]}"; do echo "######## $k"; cat $W/$k/uscita.txt; done
pulisci
echo "######## esito"; male=0
for k in "${nomi[@]}"; do
  manca=$(attesi $k | while IFS= read -r r; do grep -qE -- "$r" $W/$k/uscita.txt || echo "    manca: $r"; done)
  if [ -z "$manca" ]; then echo "ok       $k"; else echo "DIVERSA  $k"; echo "$manca"; male=1; fi
done
exit $male
