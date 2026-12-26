# ACT – Audio Calibration Toolkit

Misura, corregge ed elabora l'audio su Linux con PipeWire: un programma nativo in Rust, con
l'elaborazione in tempo reale al suo interno.

- **Misura** le casse con un microfono: sweep in più punti d'ascolto, o rumore marrone col microfono in
  movimento. Il file di calibrazione del microfono è facoltativo.
- **Calcola** la correzione: equalizzazione parametrica, livelli, ritardi, polarità; più varianti a
  confronto, allo stesso volume percepito.
- **Applica** la correzione a tutto quello che suona, con un profilo per ogni uscita che cambia da solo
  col dispositivo predefinito (casse, cuffie…).
- Importa gli equalizzatori di EasyEffects; esporta per Equalizer APO, REW, CamillaDSP, miniDSP.

*ACT measures and corrects speakers and headphones on PipeWire. The interface is in Italian only, for now.*

## Installazione

ACT si installa in tre modi. Il programma è lo stesso: anche in Flatpak l'audio passa direttamente da
PipeWire. Installane **uno solo**.

| | Correzione sempre accesa | Profili in |
|---|---|---|
| Pacchetto Arch, archivio | servizio systemd dell'utente | `~/.config/audio-calibration-toolkit` |
| Flatpak | avvio all'accesso tramite il portale | `~/.var/app/io.github.eghignatti.AudioCalibrationToolkit/config/audio-calibration-toolkit` |

**Arch, CachyOS e simili**

```
cd dist/arch && makepkg -si
```

**Archivio** `audio-calibration-toolkit-<versione>-x86_64.tar.gz` (servono PipeWire e una glibc
abbastanza recente; l'installatore controlla che il programma parta)

```
./install.sh                  # per il tuo utente, in ~/.local
sudo ./install.sh --system    # per tutti, in /usr/local
./install.sh --uninstall      # lo toglie (i profili restano)
```

**Flatpak**

```
flatpak install --user ACT.flatpak
```

Poi apri «ACT – Audio Calibration Toolkit» dal menu, o lancia `act-audio`. La guida è in
[docs/uso.md](docs/uso.md). EasyEffects e ACT non vanno tenuti accesi insieme: si contendono i suoni.

## Compilare

Servono Rust 1.85 o più recente, clang e i file di sviluppo di PipeWire.

```
cargo build --release          # target/release/act-audio e act-engine
cargo test
dist/flatpak/costruisci.sh     # Flatpak (strumenti necessari scritti nel file)
dist/archivio/crea.sh target/release
```

## Contribuire

[CONTRIBUTING.md](CONTRIBUTING.md) spiega come preparare l'ambiente, provare le modifiche senza toccare
l'audio del proprio computer e cosa c'è da fare. Com'è fatto il programma:
[docs/architettura.md](docs/architettura.md); come misura e calcola: [docs/metodo.md](docs/metodo.md).

*Contributions are welcome, in Italian or English.*

## Licenza

GPL-3.0-or-later ([COPYING](COPYING)). Parti derivate da
[RoomCurve](https://github.com/orlandinialle12/RoomCurve) (GPL-3.0) e da
[Drizza](https://github.com/reaperiani/drizza) (MIT, [LICENSES/drizza-MIT.txt](LICENSES/drizza-MIT.txt)).
