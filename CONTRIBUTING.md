# Contributing to ACT

*[Leggi in italiano](CONTRIBUTING.it.md)*

Reports, ideas and changes are welcome, in English or Italian. Code comments and the technical documents are
in Italian; the interface is in both languages.

For a large change (calculation method, file formats, audio engine) open an issue first: it avoids doing the
work twice.

## Setting up

You need Linux with PipeWire, Rust 1.85 or later, clang (libclang) and the PipeWire development files.

| | Packages |
|---|---|
| Arch | `rust clang pkgconf pipewire` |
| Debian, Ubuntu | `clang libclang-dev pkg-config libpipewire-0.3-dev` and Rust from rustup |
| Fedora | `rust cargo clippy rustfmt clang-devel pipewire-devel` |

Development happens on Arch; building on other distributions has not been tested yet.

```
git clone https://github.com/eghignatti/AudioCalibrationToolkit.git
cd AudioCalibrationToolkit
source env.sh            # optional: keeps cargo dependencies in .cargo-home/
cargo build --release    # target/release/act-audio (window) and act-engine (engine)
```

Nothing needs to be installed to try it: `target/release/act-audio` finds `act-engine` next to itself. It does
use the same configuration as an installed ACT; to keep them apart:

```
ACT_CONFIG=/tmp/act/config ACT_WORK=/tmp/act/work ACT_RUN=/tmp/act/run target/release/act-audio
```

`ACT_LANG=en` or `ACT_LANG=it` chooses the language, whatever the system uses.

## Testing changes

```
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release && prove/tutte.sh
```

- **`cargo test`**: maths, filters, formats and protocols. No audio needed.
- **`prove/tutte.sh`**: engine, measurement and service inside **private** PipeWire instances with fake
  outputs: the audio of the computer is not touched and nothing is heard. It takes about a minute and prints
  the result of each test at the end. It needs the PipeWire tools, WirePlumber, Python with numpy.
  `prove/tutte.sh flussi` runs just one; `prove/tutte.sh finestra` opens the ACT window for a few seconds.
- If you touch `crates/engine/src/serve.rs`, at least `flussi`, `servizio` and `ferma` must pass: a mistake
  there can move the wrong sounds, or close them in a loop.
- Some tests are skipped with a notice if their data is missing, because it comes from private measurements:
  `roomcurve.rs` (`ACT_REF`), `drizza.rs` (`ACT_DRIZZA_REF`, `ACT_PUNTI`), `misure_vere_se_ci_sono`
  (`ACT_PUNTI`, which also accepts your own measurements of a 2.0 system). If a change alters the results of
  the calculation, say so in the pull request: the maintainer runs the comparisons.

Before trying real speakers: low volume, and remember that the sweep starts at 18 Hz.

## Code rules

- No allocations, locks, waits or writes in the audio thread (see
  [docs/architettura.md](docs/architettura.md)).
- `act-core` and `act-dsp` do no I/O: anything new there has a test.
- The «like RoomCurve» mode and the Drizza twin exist for comparisons: their results do not change.
- No sound card names, paths or sample rates tied to one computer: start from the system defaults.
- Files already written (`.actk`, profiles, `punto.json`) must stay readable.
- No new dependencies without a reason. If `Cargo.lock` changes, rebuild `dist/flatpak/cargo-sources.json`
  with `python3 dist/flatpak/dipendenze.py`.
- Every text shown to the user is written in both languages, side by side: `tr!("italiano", "english")`,
  `t!("{n} punti", "{n} points")` (see `crates/core/src/lingua.rs`). Data is not translated: file keys and
  values, node names, options. Not sure about the Italian? Write it as best you can and say so.
- Short comments, in Italian if you can, about the why. A method taken from a paper goes in
  [docs/riferimenti.md](docs/riferimenti.md).
- No personal measurements, names or paths in tests and examples.

## Pull requests

One thing at a time, saying what changes, why, and how you tested it. If the way ACT is used changes, update
[docs/usage.md](docs/usage.md) and [docs/uso.md](docs/uso.md). Contributions are under GPL-3.0-or-later, like
the rest; if you bring in someone else's code, state its origin and (compatible) license and add the text to
`LICENSES/`.

## Packages and releases

GitHub builds the Arch package, the archive (on Debian 12, so it also runs on less recent distributions) and
the Flatpak: `.github/workflows/pacchetti.yml`, started by hand from the Actions page, when `dist/` changes, or
on a `prova/…` branch. The files are attached to the run. For a release the maintainer sets the same version in
`Cargo.toml`, `dist/arch/PKGBUILD` and the metainfo, then pushes the tag `v<version>`: the files end up in a
draft release, to be checked and published by hand.

## Where to start

Easier:
- build and try it on other distributions and sound cards, and tell how it went;
- screenshots for the metainfo, needed for Flathub;
- numbers with a decimal comma in the Italian interface;
- English translation of the technical documents in `docs/`.

Harder:
- compressor and constant volume (EBU R128) in `act-dsp`;
- cards in the Pro Audio profile, microphone and speakers on different cards: tested only with fake devices;
- guided steps in the window for a sub with its own DSP;
- the open items of the method, at the end of [docs/metodo.md](docs/metodo.md).
