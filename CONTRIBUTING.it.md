# Contribuire ad ACT

*[Read in English](CONTRIBUTING.md)*

Segnalazioni, idee e modifiche sono benvenute, in italiano o in inglese. I commenti del codice e i documenti
tecnici sono in italiano; l'interfaccia è in tutte e due le lingue.

Per una modifica grande (metodo di calcolo, formato dei file, motore audio) apri prima una issue: si evita
lavoro doppio.

## Preparare l'ambiente

Servono Linux con PipeWire, Rust 1.85 o più recente, clang (libclang) e i file di sviluppo di PipeWire.

| | Pacchetti |
|---|---|
| Arch | `rust clang pkgconf pipewire` |
| Debian, Ubuntu | `clang libclang-dev pkg-config libpipewire-0.3-dev` e Rust da rustup |
| Fedora | `rust cargo clippy rustfmt clang-devel pipewire-devel` |

Lo sviluppo si fa su Arch; sulle altre distribuzioni la compilazione non è ancora stata provata.

```
git clone https://github.com/eghignatti/AudioCalibrationToolkit.git
cd AudioCalibrationToolkit
source env.sh            # facoltativo: tiene le dipendenze di cargo in .cargo-home/
cargo build --release    # target/release/act-audio (finestra) e act-engine (motore)
```

Non serve installare niente per provare: `target/release/act-audio` trova `act-engine` accanto a sé. Usa
però la stessa configurazione di un ACT installato; per tenerli separati:

```
ACT_CONFIG=/tmp/act/config ACT_WORK=/tmp/act/lavoro ACT_RUN=/tmp/act/run target/release/act-audio
```

`ACT_LANG=en` o `ACT_LANG=it` sceglie la lingua, qualunque sia quella del sistema.

## Provare le modifiche

```
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release && prove/tutte.sh
```

- **`cargo test`**: matematica, filtri, formati e protocolli. Non serve l'audio.
- **`prove/tutte.sh`**: motore, misura e servizio dentro PipeWire **privati** con uscite finte: l'audio del
  computer non viene toccato e non si sente niente. Dura circa un minuto e alla fine scrive l'esito di ogni
  prova. Servono gli strumenti di PipeWire, WirePlumber, Python con numpy. `prove/tutte.sh flussi` ne lancia una
  sola; `prove/tutte.sh finestra` apre per qualche secondo la finestra di ACT.
- Chi tocca `crates/engine/src/serve.rs` deve passare almeno `flussi`, `servizio` e `ferma`: un errore lì
  può spostare i suoni sbagliati, o chiuderli in un giro.
- Alcune prove si saltano con un avviso se mancano i dati, che nascono da misure private: `roomcurve.rs`
  (`ACT_REF`), `drizza.rs` (`ACT_DRIZZA_REF`, `ACT_PUNTI`), `misure_vere_se_ci_sono` (`ACT_PUNTI`, che accetta
  anche misure tue di un impianto 2.0). Se una modifica cambia i risultati del calcolo, scrivilo nella pull
  request: i confronti li esegue chi mantiene il progetto.

Prima di provare con casse vere: volume basso, e ricorda che lo sweep parte da 18 Hz.

## Regole del codice

- Nel thread audio niente allocazioni, blocchi, attese o scritture (vedi
  [docs/architettura.md](docs/architettura.md)).
- `act-core` e `act-dsp` non fanno I/O: ogni novità lì ha una prova.
- Il modo «come RoomCurve» e il gemello di Drizza servono per i confronti: il loro risultato non cambia.
- Nessun nome di scheda, percorso o frequenza legati a un computer: si parte dai predefiniti del sistema.
- I file già scritti (`.actk`, profili, `punto.json`) devono restare leggibili.
- Niente dipendenze nuove senza motivo. Se cambia `Cargo.lock`, rifai `dist/flatpak/cargo-sources.json`
  con `python3 dist/flatpak/dipendenze.py`.
- Ogni testo mostrato all'utente si scrive nelle due lingue, una accanto all'altra: `tr!("italiano", "english")`,
  `t!("{n} punti", "{n} points")` (vedi `crates/core/src/lingua.rs`). I dati non si traducono: chiavi e valori
  dei file, nomi dei nodi, opzioni.
- Commenti brevi, in italiano, sul perché. Un metodo preso da un articolo va in
  [docs/riferimenti.md](docs/riferimenti.md).
- Nelle prove e negli esempi niente misure, nomi o percorsi personali.

## Pull request

Una cosa per volta, con scritto cosa cambia, perché e come l'hai provata. Se cambia l'uso, aggiorna
[docs/uso.md](docs/uso.md) e [docs/usage.md](docs/usage.md). I contributi sono sotto GPL-3.0-or-later, come il resto; se porti codice altrui
indica origine e licenza (compatibile) e aggiungi il testo in `LICENSES/`.

## Pacchetti e versioni nuove

GitHub costruisce il pacchetto Arch, l'archivio (su Debian 12, così gira anche su distribuzioni meno recenti) e
il Flatpak: `.github/workflows/pacchetti.yml`, avviato a mano dalla pagina Actions, quando cambia `dist/`, o su
un ramo `prova/…`. I file sono allegati all'esecuzione. Per una versione nuova chi mantiene il progetto scrive lo
stesso numero in `Cargo.toml`, `dist/arch/PKGBUILD` e nel metainfo, poi manda l'etichetta `v<versione>`: i file
finiscono in una bozza della pagina di rilascio, da controllare e pubblicare a mano.

## Da dove cominciare

Più semplici:
- compilare e provare su altre distribuzioni e altre schede audio, e raccontare com'è andata;
- schermate per il metainfo, necessarie per Flathub;
- numeri con la virgola decimale nell'interfaccia in italiano;
- traduzione in inglese dei documenti tecnici in `docs/`.

Più impegnative:
- compressore e volume costante (EBU R128) in `act-dsp`;
- schede in profilo Pro Audio, microfono e casse su schede diverse: provate solo con dispositivi finti;
- percorso guidato nella finestra per il sub con DSP proprio;
- le voci aperte del metodo, in fondo a [docs/metodo.md](docs/metodo.md).
