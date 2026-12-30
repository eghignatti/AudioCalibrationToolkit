# Architettura

Due programmi: `act-audio` (la finestra) e `act-engine` (riga di comando: motore, misura, calcolo, servizio).
La finestra non parla con PipeWire: lancia `act-engine` come processo figlio, oppure scrive un profilo che il
servizio applica.

## I pacchetti

| Cartella | Cosa contiene | Dipende da |
|---|---|---|
| `crates/core` | matematica di misura e calcolo, senza I/O: sweep, deconvoluzione, smussamenti, curve obiettivo, EQ automatica, livelli, ritardi, incroci, import, export | – |
| `crates/dsp` | elaborazione in tempo reale, senza I/O: biquad, ritardi frazionari, convolutore, limitatore, catena completa, profilo | `core` |
| `crates/session` | dal punto misurato al profilo: lettura dei file, calcolo, verifica, progetti `.actk`, percorsi | `core`, `dsp` |
| `crates/extdsp` | DSP esterni via USB (the t.racks DSP 4x4 Mini e Mini Pro) | – |
| `crates/engine` | `act-engine`: nodi PipeWire, misura, servizio, comandi | tutti i precedenti |
| `crates/app` | `act-audio`: finestra egui | `core`, `dsp`, `session`, `extdsp` |

`dist/` contiene pacchetto Arch, Flatpak, archivio con installatore, unità systemd e regola udev; `prove/` le
prove su PipeWire privati.

## Il percorso dell'audio

```
applicazione → act_<uscita>_sink → act_<uscita>_filter → <uscita> (dispositivo)
               sink virtuale         catena di act-dsp
```

- `engine/src/pw.rs`: connessione, `FilterNode` (nodo `pw_filter`), `Linker` (crea i collegamenti e li rifà se
  cadono). Tutto ha `object.linger = false`: chiuso il programma non resta niente.
- `engine/src/rt.rs`: la parte nel thread audio. Configurazioni nuove e vecchie viaggiano su code senza lock
  (`rtrb`); si preparano e si liberano sempre fuori dal thread audio. Volume e stato sono variabili atomiche.
- `dsp/src/graph.rs`: `GraphConfig` (matrice, gestione dei bassi, per canale livello, polarità, ritardo, EQ,
  FIR) → `Core` → `Graph`. Una configurazione nuova gira a vuoto finché i filtri sono a regime, poi parte una
  dissolvenza: nessuno scatto.
- Dentro la catena si calcola in `f64`. Alla fine c'è un limitatore a picco vero (−1 dBTP).
- La frequenza è quella del grafo di PipeWire: se cambia, i filtri si ridisegnano e i FIR si ricampionano.

**Regola:** nel thread audio niente allocazioni, lock, file, messaggi o attese.

## Il servizio

`act-engine serve` (`engine/src/serve.rs`; il comportamento completo è descritto in testa al file) tiene un
engine figlio per ogni `uscite/<uscita>.json` e sposta i suoni delle applicazioni sull'uscita ACT del
dispositivo predefinito, scrivendo `target.object` nella metadata "default". Punti delicati:

- il dispositivo predefinito resta quello vero: non diventa mai un'uscita ACT;
- non si spostano loopback, filtri (`node.link-group`) e nodi con `node.dont-move`: si chiuderebbe un giro. Il
  registro non pubblica tutte le proprietà: si leggono dall'evento `info` del nodo;
- un flusso spostato a mano dall'utente resta dov'è stato messo;
- due ACT accesi insieme non correggono due volte la stessa uscita.

Il servizio lo accende systemd (pacchetto, archivio) o il portale Background (Flatpak, con `--retry`):
`app/src/servizio.rs`. Finestra e servizio si vedono attraverso `servizio.lock` (bloccato finché gira),
`servizio.json` (stato) e `servizio.ferma` (richiesta di chiusura): in Flatpak i processi non si vedono fra loro.
In Flatpak il contesto PipeWire deve avere `media.category = Manager`, altrimenti WirePlumber non dà i permessi.

## La finestra

`app/src/main.rs` ha lo stato (`App`); le schede sono in `progetto.rs`, `misura.rs`, `correzione.rs` (con
`ascolto.rs`) ed `extdsp.rs`. `jobs.rs` gestisce i processi `act-engine`, `store.rs` progetto e impostazioni,
`plot.rs` i grafici, `stile.rs` tema, colori e comandi comuni. Le spiegazioni vanno solo nei popup
(`stile::Aiuto`); i colori si chiedono a `stile.rs`, così valgono nei due temi. I calcoli lunghi girano in thread a parte.

## File

| File | Dove | Formato |
|---|---|---|
| progetto | dove vuole l'utente, `.actk` | ZIP: `progetto.json`, `calibrazione/`, `pK/`, `rumore/`, `varianti/<id>/` |
| punto misurato | `pK/punto.json` | JSON (`core::measure::PointFile`), con `rec.wav` per rianalizzare |
| profilo attivo | `~/.config/audio-calibration-toolkit/uscite/<uscita>.json` e `.info` | JSON (`dsp::Profile`) |
| copie di lavoro | `~/.cache/audio-calibration-toolkit/aperti/` | cartelle |
| stato del servizio | `$XDG_RUNTIME_DIR/audio-calibration-toolkit/` | vedi sopra |

I percorsi stanno tutti in `session/src/paths.rs`. I JSON hanno un numero di versione; i file si scrivono in modo
atomico, perché l'engine rilegge il profilo appena cambia.

## Variabili d'ambiente

| Variabile | Effetto |
|---|---|
| `ACT_CONFIG`, `ACT_WORK`, `ACT_RUN` | altre cartelle per configurazione, copie di lavoro, stato del servizio |
| `ACT_ENGINE` | percorso di `act-engine` per la finestra |
| `ACT_DEBUG=1` | `act-engine` stampa porte e proprietà viste |
| `ACT_DSP_FINTO=stato.json` | al posto del DSP vero ne usa uno simulato, che parte dallo stato salvato con `act-engine dsp --json` |
| `ACT_DSP_DEBUG=1` | stampa le trame scambiate con il DSP esterno |
| `ACT_SHOT=file.ppm` | la finestra fa quello che dicono le altre `ACT_SHOT_*`, salva una schermata e si chiude (`app/src/prove.rs`) |
| `ACT_LANG` | `it` o `en`: lingua dei messaggi; senza, quella del sistema (`core/src/lingua.rs`) |
| `ACT_REF`, `ACT_DRIZZA_REF`, `ACT_PUNTI` | dati per le prove di confronto (vedi [CONTRIBUTING](../CONTRIBUTING.it.md)) |

## DSP esterno

`extdsp` parla con il DSP via hidraw. Il protocollo non è documentato dal produttore: viene da due progetti liberi
citati in `extdsp/src/lib.rs`. I comandi possibili sono solo quelli degli elenchi chiusi `Read` e `Write`: PIN di
blocco, preset di fabbrica, ripristino e riavvio **non vanno aggiunti**, possono rendere inutilizzabile
l'apparecchio.

Per cambiare qualcosa si prepara la `Config` voluta: `edit.rs` trova le scritture che servono (prima i collegamenti, poi
ciò che abbassa il volume, i guadagni in su a passi), `Device::apply` le manda, `Device::verify` rilegge e confronta.
La scheda (`app/src/extdsp.rs`, comandi in `extdsp/canali.rs`) manda ogni modifica e verifica quando ci si ferma.
`finto.rs` è il DSP simulato delle prove.
