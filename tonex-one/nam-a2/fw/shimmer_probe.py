#!/usr/bin/env python3
"""Records Shimmer Plate (Reverb type 7, fw v1.3.71) on the pedal, beside Cloud and Ambient Shimmer.

Re-amps a plucked 220 Hz note (A3) over USB through a stand-in preset that holds only the reverb,
once per Shimmer Plate interval and once each for Cloud and Ambient Shimmer at the same knobs, and
saves each take as a WAV. For each, the tail (1.0 .. 6.0 s after the pluck, the dry note gone)
is measured at the note (220 Hz), an octave up (440), a fifth up (330) and an octave down (110),
plus the time it takes to fall 30 dB. With --runaway, full Decay / no Damping / full Shimmer takes
40 s of each interval after a noise burst, to check it settles on the hardware too. The pedal's
CPU reading is averaged with Shimmer Plate on and with the reverb off.

    python fw/shimmer_probe.py --out <folder> [--runaway] [--slot 15]

RAM only (SLOT_SET_STATE, FX_SET_TONE on a slot in RAM, Program Change). Close OpenRig first.
"""

import argparse
import json
import os
import statistics
import sys
import threading
import time
import wave

import numpy as np
import rtmidi
import sounddevice as sd

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pedal_midi import select_slot, set_param
from click_probe import CC_ROUTE, CC_USB_REAMP, DEF_ORDER, RATE, ROUTE_TO_CC, find_device, find_port, ping

FX_REVERB = 8
INTERVALS = ["+1 Oct", "+5th", "+1 Oct & +5th", "-1 Oct"]
KNOBS = [100, 36, 100, 84]
GAIN = 1.0  # --level-db  # Decay, Damping, Mix (high, so the tail is easy to measure), Shimmer / Width


def stand_in(out, slot, model, p):
    fx = [[0, 0, 0, 0, 0, 0] for _ in range(14)]
    if model is not None:
        fx[FX_REVERB] = [1, model] + list(p)
    msg = [0xF0, 0x7D, 0x4E, 0x32, 0x35, slot & 0x0F, 64, 64, 64, 64, 100, 1, 0] + DEF_ORDER
    for b in fx:
        msg += [v & 0x7F for v in b]
    out.send_message(msg + [0xF7])
    time.sleep(0.05)


def set_interval(out, slot, iv):
    """FX_SET_TONE (0x3F) for `slot`: cuts off, no flags, the reverb extras byte = the interval."""
    out.send_message([0xF0, 0x7D, 0x4E, 0x32, 0x3F, slot & 0x0F, 0, 127, 0, 127, 0, 0, 0, iv & 3, 0xF7])
    time.sleep(0.05)


def pluck(n):
    """A plucked A3: harmonics 1..6 falling off, 0.5 s decay, gone after 0.6 s."""
    t = np.arange(n) / RATE
    env = np.where(t < 0.6, np.exp(-t / 0.15) * np.minimum(t / 0.002, 1.0), 0.0)
    x = sum((0.6 ** (k - 1)) * np.sin(2 * np.pi * 220.0 * k * t) for k in range(1, 7))
    return GAIN * 0.25 * env * x


def burst(n):
    rng = np.random.default_rng(11)
    t = np.arange(n) / RATE
    return np.where(t < 0.2, GAIN * 0.2 * rng.uniform(-1, 1, n), 0.0)


def take(out, spk, line, slot, signal, seconds):
    sig = signal(int((seconds + 1.0) * RATE)).astype(np.float32)
    rec, lock, pos = [], threading.Lock(), [0]
    start = [None]

    def out_cb(outdata, frames, t, status):
        i = pos[0]
        chunk = sig[i:i + frames]
        outdata[:] = 0
        outdata[:len(chunk), 0] = chunk
        outdata[:len(chunk), 1] = chunk
        pos[0] += frames

    def in_cb(indata, frames, t, status):
        with lock:
            rec.append(indata.copy())

    select_slot(out, slot & 0x0F)
    time.sleep(0.3)
    ost = sd.OutputStream(device=spk, samplerate=RATE, channels=2, dtype="float32", callback=out_cb,
                          extra_settings=sd.WasapiSettings(exclusive=True))
    ist = sd.InputStream(device=line, samplerate=RATE, channels=2, dtype="float32", callback=in_cb)
    with ist:
        time.sleep(0.3)  # silence before the pluck: the onset is found in the recording
        with ost:
            time.sleep(seconds)
    x = np.concatenate(rec).astype(np.float64)
    # Align on the pluck: the first sample above -40 dBFS.
    on = np.argmax(np.abs(x[:, 0]) > 0.01)
    return x[on:on + int(seconds * RATE) - int(0.4 * RATE)]


def energy(x, f):
    """Energy within 2 % of f (Hann-windowed spectrum)."""
    w = np.hanning(len(x))
    spec = np.abs(np.fft.rfft(x * w)) ** 2
    fr = np.fft.rfftfreq(len(x), 1.0 / RATE)
    return float(np.sum(spec[np.abs(fr - f) < 0.02 * f]))


def t30(x):
    win = int(0.05 * RATE)
    lv = [np.sqrt(np.mean(x[i:i + win] ** 2)) for i in range(0, len(x) - win, win)]
    ipk = int(np.argmax(lv))
    for k in range(ipk, len(lv)):
        if lv[k] < lv[ipk] * 0.0316:
            return round((k - ipk) * 0.05, 2)
    return None


def save_wav(path, x):
    y = np.clip(x, -1, 1)
    with wave.open(path, "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes((y * 32767).astype("<i2").tobytes())


def cpu(out, inp, n=16):
    vals = []
    for _ in range(n):
        vals.append(ping(out, inp)["cpu"])
        time.sleep(0.1)
    return round(statistics.mean(vals), 1), min(vals), max(vals)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--slot", type=int, default=15)
    ap.add_argument("--runaway", action="store_true")
    ap.add_argument("--runaway-only", action="store_true")
    ap.add_argument("--level-db", type=float, default=-20.0, help="input level against a full-scale pluck / burst")
    args = ap.parse_args()
    global GAIN
    GAIN = 10 ** (args.level_db / 20.0)
    os.makedirs(args.out, exist_ok=True)

    out, inp = rtmidi.MidiOut(), rtmidi.MidiIn()
    inp.ignore_types(sysex=False)
    out.open_port(find_port(out))
    inp.open_port(find_port(inp))
    spk, line = find_device("output"), find_device("input")
    st = ping(out, inp)
    if st["fw"] != "1.3.71":
        sys.exit(f"the pedal runs {st['fw']}, not 1.3.71: RAM-boot the build first")
    res = {"firmware": st["fw"], "knobs": KNOBS, "takes": {}}
    takes = [(f"shimmer_plate {INTERVALS[i]}", 7, i) for i in range(4)]
    takes += [("cloud", 6, 0), ("ambient_shimmer", 4, 0)]
    if args.runaway_only:
        takes = []
    try:
        set_param(out, CC_ROUTE, 0)
        set_param(out, CC_USB_REAMP, 127)
        for name, model, iv in takes:
            stand_in(out, args.slot, model, KNOBS)
            select_slot(out, args.slot)
            set_interval(out, args.slot, iv)
            x = take(out, spk, line, args.slot, pluck, 8.0)
            fname = name.replace(" ", "_").replace("&", "and").replace("+", "up").replace("-", "down") + ".wav"
            save_wav(os.path.join(args.out, fname), x)
            tail = x[int(1.0 * RATE):int(6.0 * RATE), 0]
            e220 = energy(tail, 220.0) + 1e-20
            res["takes"][name] = {
                "wav": fname,
                "vs_note_db": {f: round(10 * np.log10((energy(tail, f) + 1e-20) / e220), 1) for f in (110.0, 330.0, 440.0, 660.0, 880.0)},
                "t30_s": t30(x[:, 0]),
                "peak_dbfs": round(20 * np.log10(np.max(np.abs(x)) + 1e-12), 1),
                "lr_corr": round(float(np.corrcoef(tail, x[int(1.0 * RATE):int(6.0 * RATE), 1])[0, 1]), 2),
            }
            print(name, json.dumps(res["takes"][name]), flush=True)

        if args.runaway_only:
            pass
        else:
            stand_in(out, args.slot, 7, KNOBS)
            select_slot(out, args.slot)
            time.sleep(0.5)
            res["cpu_shimmer_plate"] = cpu(out, inp)
            stand_in(out, args.slot, 6, KNOBS)
            select_slot(out, args.slot)
            time.sleep(0.5)
            res["cpu_cloud"] = cpu(out, inp)
            stand_in(out, args.slot, None, KNOBS)
            select_slot(out, args.slot)
            time.sleep(0.5)
            res["cpu_reverb_off"] = cpu(out, inp)
            print("cpu (mean, min, max): shimmer plate", res["cpu_shimmer_plate"], "cloud", res["cpu_cloud"],
                  "off", res["cpu_reverb_off"], flush=True)

        if args.runaway or args.runaway_only:
            for iv in [4, 0, 1, 2, 3]:  # 4: Cloud at the same settings, the baseline
                stand_in(out, args.slot, 6 if iv == 4 else 7, [127, 0, 127, 127])
                select_slot(out, args.slot)
                set_interval(out, args.slot, iv & 3)
                x = take(out, spk, line, args.slot, burst, 40.0)
                name = "Cloud" if iv == 4 else INTERVALS[iv]
                lv = lambda a, b: round(20 * np.log10(np.sqrt(np.mean(x[int(a * RATE):int(b * RATE), 0] ** 2)) + 1e-12), 1)
                r = {"peak_dbfs": round(20 * np.log10(np.max(np.abs(x)) + 1e-12), 1),
                     "1-2s_dbfs": lv(1, 2), "18-19s_dbfs": lv(18, 19), "37-38s_dbfs": lv(37, 38)}
                res[f"runaway {name}"] = r
                print("runaway", name, json.dumps(r), flush=True)
    finally:
        select_slot(out, st["slot"] & 0x0F)
        set_param(out, CC_USB_REAMP, 0)
        set_param(out, CC_ROUTE, ROUTE_TO_CC.get(st["route_mode"], 0))
        time.sleep(0.2)
    with open(os.path.join(args.out, "shimmer_probe.json"), "w") as f:
        json.dump(res, f, indent=2)


if __name__ == "__main__":
    main()
