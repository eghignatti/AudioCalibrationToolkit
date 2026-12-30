# ACT – how to use it

*[Leggi in italiano](uso.md)*

## Starting

```
act-audio
```

Or from the menu, «ACT – Audio Calibration Toolkit». Installing and building: [README](../README.md).
`act-audio` looks for `act-engine` in its own folder (or `ACT_ENGINE=path`).

The window shows values, states and warnings; explanations appear when you rest the mouse on a control or on
the «i» next to a title, even if the control is disabled (and then they say why). The buttons with a speaker
icon make the speakers play. Colors follow the light or dark theme of the system.

At the top: the project menu (its name), «Save», the tabs and, on the right, what is playing and where, and
the language. By default it follows the system: Italian if the system is in Italian, English otherwise. On the
command line the language is chosen the same way, or with `ACT_LANG=en|it`.

## Projects

A project is one `.actk` file per system, saved wherever you like. It holds the settings of the system
(output, channels, microphone, level), the microphone calibration (copied inside), the measured points with
the original recordings (so they can be analyzed again when the method improves), and the **variants** of the
correction, each with its choices, the calculated profile, the leave-one-out check and the check measurement.
Open the file again and everything is there.

- Click the project name, top left: new project, open, recent files, save as, import measurements. Next to it,
  «Save»: colored when there are unsaved changes (the dot in the window title says so too); when you close or
  change project ACT asks whether to save them. The last project opens again at start.
- Importing measurements: a new project from a folder of `act-engine measure --save` (p1, p2, …).
- The file is a ZIP archive (JSON and WAV): any program can open it. About 2 MB per point. A project made in
  one language opens in the other; the names of the variants stay as they were created.
- If ACT closes badly, it offers to recover the unsaved project the next time.

Outside the project only these remain, in `~/.config/audio-calibration-toolkit/` (the full name, because `act`
is also another program that uses `~/.config/act/`):
- `impostazioni.json`: recent files, last folders used, language;
- `uscite/<output>.json`: the profile that the engine applies to that output (used even with the window closed).

While it is open, the project lives in a working copy in `~/.cache/audio-calibration-toolkit/aperti/`, removed
on closing. In Flatpak the same folders are inside `~/.var/app/<id>/`. For testing: `ACT_CONFIG`, `ACT_WORK`
(working copies) and `ACT_RUN` (service state), each `=folder`.

## 1 · Measure

The system and the points on the left, the measured responses on the right.

- «Output»: the device of the speakers (not the ACT one). «Channels»: FL and FR for a 2.0. The round arrow
  reads the devices again.
- «Microphone» and its «Input»; «Calibration»: optional file (without it: no boosts above 8 kHz, correction
  up to 16 kHz).
- «Level» of the sweep: start from −20 dBFS and turn up the speakers until the signal-to-noise ratio (SNR, next
  to each point) is above 40–50 dB. After that, do not touch the volume. A point with a weak or missing signal
  has a warning.
- «Points»: 9 in the suggested layout (mouse on the «i» next to the title). Measure or redo one point (the next
  one to measure is colored); the speaker with «»» on the right measures from there to the last one in a row,
  with a pause to move the microphone (two notes = move, three notes = done).

Measurement type (top left):
- Sweep at the points (standard): the one above. It gives impulse responses, delays, spread between the points
  and the leave-one-out check.
- Brown noise with a moving microphone (like Drizza): each speaker plays brown noise for the chosen duration (15
  seconds by default), one at a time; meanwhile slowly move the microphone around the listening area, at ear
  height (about half a meter around the head, back and forth, left and right, a little up and down). Three
  notes at the end. The result is the average along the path, in a single measurement (in the project, in
  `rumore/`). No delays, polarity, direct-sound curve or leave-one-out check. The graph compares it with the
  average of the sweep points, if there are any.

In the graphs the legend is above the curves: click an entry to hide or show it, Alt+click keeps only that one.

Both measurements can be in the same project: each variant chooses which one to use («Measurements» in the
Correction tab), so they can also be compared by listening.

## 2 · Correction

EQ method («EQ» list):
- «ACT» (default): free bells optimized together, weighted by the spread between the points.
- Like RoomCurve: RoomCurve's autoPEQ, for comparisons.
- «Drizza»: twin of [Drizza](https://github.com/reaperiani/drizza) (by reaperiani, MIT license, ported with
  their agreement). 16 fixed bells from 25 Hz to 18 kHz (Q 2.26), each one brings its band towards the average
  of the bands; the amount works like the plugin's Amount (100 % = about 30 % of the correction, 150 % = all of
  it); automatic gain against clipping; no levels or delays between the speakers. One profile per speaker =
  Dual Mono, one profile for all = Stereo Linked. The measurements are ACT's (sweep at the points) instead of
  brown noise with a moving microphone: on average they give the same result.

Starting point: flat curve, ACT EQ, normal strength, 16 bands, L and R linked above 300 Hz, range
35 Hz–17 kHz. «Bands» is the maximum number of bells per channel (the calculation stops earlier if another one
is not needed; with L and R linked above a frequency, the shared bells count in the total). A range chosen by
hand also applies without a microphone calibration (unticked, «auto», the calculation finds it, up to 16 kHz
without calibration); without calibration there are no boosts above 8 kHz.

Before calculating, the graph is a preview: measurement (average of the points), target curve and two dashed
lines at the limits of the range, updated while you change curve and range. After «Calculate» the correction,
the predicted response and the bells appear. If you change the choices of a calculated variant you go back to
the preview of the new choices, until you calculate.

Variants: with the choices at the top, «Calculate» creates a new variant with those choices and a name made from
them; if there is already a variant with the same choices, it calculates that one again. The popup of the button
says what it will do. The list of variants is on the left of the graph: click to see one (the choices at the top
become its own, to start from for the next one), double click to play it, right click to rename it (Enter
confirms, Esc cancels), bin to delete it (asks for confirmation). Below the name, the check if it was done.
Importing from EasyEffects creates a variant from the equalizer of an EasyEffects preset
(`~/.local/share/easyeffects/output/`, or `~/.var/app/com.github.wwmm.easyeffects/data/easyeffects/output/` if it
is installed as a Flatpak): the profile is the one of the preset and is not calculated; the tab shows the
correction, the predicted response on the average of the points, the filters and what cannot be reproduced (the
other effects). Use it to compare it by ear with ACT's corrections.

Target curve: «Flat» (default) makes the in-room response flat at the listening position; «Flat on the direct
sound» is the same below 200 Hz, above 500 Hz it makes the direct sound of the speaker flat and leaves the room
its own trend (the graph shows the estimated direct sound). Then the check (leave-one-out): how well the
correction holds at the points not used to calculate it (it is the most honest number to compare different
choices). Export writes the files for other programs in the folder you choose. Below the graph: the table per
channel and, to open with a click, the bells, the check with the microphone and the engine log.

### Playing (in the Correction tab)

Click a variant: shows it. Double click: plays it (green light next to the name) and, if the engine is off,
starts it: the output «ACT – output name» appears, to be chosen in the audio settings or in the program that is
playing. Above the list: «Bypass» (the room without correction) and stop. Moving from one variant to another or to
bypass is a crossfade, with no break in the audio. All variants (imported ones too) and bypass sound equally
loud: same perceived volume (A-weighting) on the average of the measured points, with all their peaks below
0 dB, so the engine does not lower any of them on its own and the comparison does not favor the loudest one.
Closing the window stops the engine.

With the service on (below) the window does not start its own engine: the double click writes the profile of the
output of the project and the service applies it, even with the window closed. Above the list: «Bypass» and
«Remove ACT» (the service stops correcting that output). If the output is playing a profile from another project,
it says so there. Projects without measurements (headphones, for example): choose the output in the Measure tab,
then import from EasyEffects in the Correction tab and double click.

Check with the microphone (below the graph): with the variant shown playing and bypass off, microphone at point
1, it measures through ACT and compares with the prediction (saved in the variant).

## Service (always-on correction)

Turn it on and off with «Always-on correction» in the Correction tab: it starts at once and at every login, even
without the window. With the package or the archive it is the systemd user service `act-engine`; in Flatpak the
start at login goes through the system portal, which may ask for permission. If EasyEffects is running it takes
the sound and ACT does not correct it: the window warns you.

`act-engine serve` keeps the correction on for every output that has a profile in
`~/.config/audio-calibration-toolkit/uscite/` (the window writes it with the double click): each one gets the
output «ACT – <output>». Like EasyEffects: in the audio panel of the system you always choose the real device
(speakers, headphones), and the service moves the sound of the applications to the ACT output of that device,
with its variant; change device, and output and correction change. An application moved by hand (pavucontrol) to a
managed device goes through its ACT output and stays there. Do not choose the «ACT – …» outputs as default: if it
happens, the service puts the real device back. When the service stops, the sound goes back to the devices
(`--no-follow`: moves nothing). An engine that crashes restarts by itself. With systemd: messages with
`journalctl --user -u act-engine -f`, and after an update `systemctl --user restart act-engine` to use the new
version. If PipeWire closes, the service exits with an error and systemd restarts it; in Flatpak (`--retry`) it
tries again by itself every 2 seconds.

## External DSP

A tab to control the DSP of the sub connected by USB (for now the t.racks DSP 4x4 Mini and Mini Pro).
- **Strips:** for the 4 inputs and 4 outputs, real-time level, gain, mute (M) and polarity (Ø). The name at the top
  chooses the channel shown below.
- **Chosen output:** name, summed inputs, delay, high-pass and low-pass, 7-band PEQ (in the table or by dragging the
  points in the graph), compressor and limiter. For an input: name and gate.
- **Linked with:** linked channels share the same settings (except name and summed inputs); a channel you link takes those of the channel shown, gain
  included (it asks first).
- **Presets:** the drop-down loads a preset of the DSP, «Save to the DSP…» saves what you hear. Without saving, the
  changes last until a preset is loaded.
- **Going back:** «Undo» takes back the last change, «As it was» all of them. Before the first change ACT saves the
  state in `~/.config/audio-calibration-toolkit/dsp/prima-….json` (it keeps the last 20): take it back with
  «From file…».

You hear the changes at once; gains rise in steps of 1 dB. When you stop, ACT reads the DSP back and checks. The curve
in the graph is an estimate, because the manufacturer does not document its filters. Mute does not
show in the meters. While the tab is open the DSP is taken by ACT; move to another
tab and it is free again for the manufacturer's program.

Once only, it needs a udev rule that gives the user of the session access to the DSP (then reconnect the DSP). The
Arch package installs it; in Flatpak you also need
`flatpak override --user --device=all io.github.eghignatti.AudioCalibrationToolkit`:

```
echo 'SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0168", ATTRS{idProduct}=="0821", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/70-act-dsp-tracks.rules
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw --action=change
```

From a terminal: `act-engine dsp [--json FILE] [--levels SECONDS]`. To change it (see
`act-engine dsp --help`):
- `--out N` with `--delay-ms`/`--delay-samples`, `--gain DB`, `--lpf HZ:SLOPE|off`, `--hpf HZ:SLOPE|off`,
  `--polarity normal|inverted`: changes output N, reads it back and checks. For two linked outputs set the first
  one (the DSP updates the other). A higher gain on an output that is playing needs `--allow-louder`.
- `--backup SLOT NAME`: saves the active configuration to a free user preset (U01–U30; one already in use only
  with `--overwrite`; never the factory preset). That preset becomes the active one.
- `--restore FILE`: puts everything back (inputs, outputs, PEQ, matrix, links, names) as in the state saved with
  `--json`, and checks that the configuration is identical.
- `ACT_DSP_DEBUG=1` prints the frames sent and received.

### Settings of the sub (hybrid system)

Two measurement passes at the same points and at the same sound card volume: speakers only (sub off) and sub only
(speakers off, neutral DSP: low-pass off, delay 0, normal polarity; first
`act-engine dsp --json sub-state.json`). Then:

```
act-engine sub-fit --mains SPEAKERS --sub SUB --caps tracks --measured sub-state.json --out 1 [--current FILE]
```

It prints the deviation from flat (before and after ACT's EQ) with the speakers only, with the sub as measured and
with the proposal. Then the proposal (low-pass, delay, gain, polarity) with the `act-engine dsp` command ready to
use, the alternatives and the warnings (sub arriving late, unreliable measurement, much higher gain).
`--caps generic|knobs` for any DSP or a sub with knobs.

## Listening comparisons with EasyEffects and without correction

```
act-engine import-ee ~/.local/share/easyeffects/output/Speaker.json --like ACT.json --profile EE.json
act-engine level --points FOLDER --ref ACT.json --set EE.json --bypass NONE.json
```

`import-ee` reads the equalizer of an EasyEffects preset («RLC (BT)» bells, shelves, high-pass and low-pass, mute
and solo, input and output gain; a warning for the other effects) and writes a profile with the same outputs as
ACT.json. `level` brings the profiles to the same perceived volume (A-weighting on the average of the points) with
all peaks below 0 dB: the engine then does not take a different headroom from each profile. To switch between them
without changing output, copy the chosen profile over the file the engine is following (`--profile`): it reloads it
with a crossfade.

## Good to know

- If that output already has an ACT engine started from the command line, the window does not start a second one:
  close the other one first.
- Sample rate: ACT works at the rate of the PipeWire graph, whatever it is, and follows it if it changes (filters
  are redesigned, FIRs are resampled). There is a short silence during the change. A project must be measured all at
  the same rate; the profile then works at any rate. If the rate changes during a measurement, the measurement
  stops and has to be done again.
- Without `--target`, `--out`, `--in` the command line uses the default output and microphone of the system.
- Cards whose channels have no position (AUX0, AUX1, …, «Pro Audio» profile): channels are taken in order: 2 = left
  and right, 3 = the sub too, 6 = 5.1, 8 = 7.1.
- `sub-fit` starts from a generic DSP; the t.racks needs `--caps tracks`.
