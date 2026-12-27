# ACT – Audio Calibration Toolkit

*[Leggi in italiano](README.it.md)*

Measures, corrects and processes audio on Linux with PipeWire: a native program written in Rust, with its
own real-time processing.

- **Measures** the speakers with a microphone: sweeps at several listening positions, or brown noise with a
  moving microphone. A microphone calibration file is optional.
- **Calculates** the correction: parametric EQ, levels, delays, polarity; several variants to compare, at the
  same perceived volume.
- **Applies** the correction to everything that plays, with one profile per output that switches by itself
  with the default device (speakers, headphones…).
- Imports EasyEffects equalizers; exports to Equalizer APO, REW, CamillaDSP, miniDSP.

The interface is in English and Italian: it follows the language of the system, and you can change it at the
top right of the window.

## Installation

There are three ways to install ACT. The program is the same: even in Flatpak the audio goes straight
through PipeWire. Install **only one** of them.

| | Always-on correction | Profiles in |
|---|---|---|
| Arch package, archive | systemd user service | `~/.config/audio-calibration-toolkit` |
| Flatpak | started at login through the portal | `~/.var/app/io.github.eghignatti.AudioCalibrationToolkit/config/audio-calibration-toolkit` |

**Arch, CachyOS and similar**

```
cd dist/arch && makepkg -si
```

**Archive** `audio-calibration-toolkit-<version>-x86_64.tar.gz` (needs PipeWire and a fairly recent glibc;
the installer checks that the program starts)

```
./install.sh                  # for your user, in ~/.local
sudo ./install.sh --system    # for everyone, in /usr/local
./install.sh --uninstall      # removes it (the profiles stay)
```

**Flatpak**

```
flatpak install --user ACT.flatpak
```

Then open «ACT – Audio Calibration Toolkit» from the menu, or run `act-audio`. The guide is in
[docs/usage.md](docs/usage.md). Do not keep EasyEffects and ACT running together: they compete for the sound.

## Building

You need Rust 1.85 or later, clang and the PipeWire development files.

```
cargo build --release          # target/release/act-audio and act-engine
cargo test
dist/flatpak/costruisci.sh     # Flatpak (the tools it needs are listed in the file)
dist/archivio/crea.sh target/release
```

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) explains how to set up, how to test changes without touching the audio of
your computer, and what there is to do. The documents on how the program is built
([docs/architettura.md](docs/architettura.md)) and how it measures and calculates
([docs/metodo.md](docs/metodo.md)) are in Italian. Contributions are welcome in English or Italian.

## License

GPL-3.0-or-later ([COPYING](COPYING)). Parts derived from
[RoomCurve](https://github.com/orlandinialle12/RoomCurve) (GPL-3.0) and from
[Drizza](https://github.com/reaperiani/drizza) (MIT, [LICENSES/drizza-MIT.txt](LICENSES/drizza-MIT.txt)).
