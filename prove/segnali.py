"""Segnali di prova in una cartella: rumore bianco (in.wav, in.npy) e silenzio (silenzio.wav)."""
import struct, sys, wave
import numpy as np

d, fs = sys.argv[1], 48000
x = np.random.default_rng(1).normal(0, 0.1, (4 * fs, 2)).astype("<f4")
np.save(f"{d}/in.npy", x)
b = x.tobytes()
fmt = struct.pack("<HHIIHH", 3, 2, fs, fs * 8, 8, 32)  # float 32 bit, stereo
with open(f"{d}/in.wav", "wb") as f:
    f.write(b"RIFF" + struct.pack("<I", 36 + len(b)) + b"WAVEfmt " + struct.pack("<I", 16) + fmt)
    f.write(b"data" + struct.pack("<I", len(b)) + b)
with wave.open(f"{d}/silenzio.wav", "wb") as w:
    w.setnchannels(2), w.setsampwidth(2), w.setframerate(fs)
    w.writeframes(bytes(60 * fs * 4))
