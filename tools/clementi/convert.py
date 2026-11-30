#!/usr/bin/env python3
"""Convert dump-fingering.ily logs into PIG-format fingering files.

Usage: convert.py <log dir> <output dir>

Each output line: `id onset offset pitch 64 64 channel finger`, where channel 0 is the
right hand (upper staff), 1 the left hand (lower staff), and finger is 1-5 (negative
for the left hand, as in PIG) or 0 when the edition gives no fingering for that note.
Times assume a quarter note = 100 bpm (one whole note = 2.4 s).
"""

import re
import sys
from collections import defaultdict
from pathlib import Path

WHOLE_NOTE_SECONDS = 2.4
NAMES = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"]


def parse_digits(text):
    """Digits as integers; skips anything that isn't a plain finger number."""
    return [int(d) for d in text.split() if re.fullmatch(r"\d+", d)]


def spelled(midi):
    return f"{NAMES[midi % 12]}{midi // 12 - 1}"


def convert(log_path):
    # (voice, time) -> list of notes; (voice, time) -> broadcast digits
    slots = defaultdict(list)
    broadcast = {}
    order = []
    for line in log_path.read_text().splitlines():
        cols = line.split("\t")
        if cols[0] == "NOTE":
            _, voice, staff, time, pitch, length, tied, digits = cols
            key = (voice, float(time))
            if key not in slots:
                order.append(key)
            slots[key].append(
                {
                    "voice": voice,
                    "staff": staff,
                    "time": float(time),
                    "pitch": int(pitch),
                    "length": float(length),
                    "tied": tied == "1",
                    "own": parse_digits(digits),
                }
            )
        elif cols[0] == "CHORD":
            _, voice, staff, time, digits = cols
            broadcast[(voice, float(time))] = parse_digits(digits)

    notes = []
    stats = defaultdict(int)
    for key in order:
        group = sorted(slots[key], key=lambda n: n["pitch"])
        digits = broadcast.get(key, [])
        without_own = [n for n in group if not n["own"]]
        for n in group:
            n["finger"] = n["own"][0] if n["own"] else 0
        if digits:
            if len(without_own) == 1:
                # One note: extra digits are finger substitutions; keep the first
                without_own[0]["finger"] = digits[0]
            elif len(digits) == len(without_own):
                # Chord fingering written after the chord, bottom to top
                for n, d in zip(without_own, digits):
                    n["finger"] = d
            else:
                stats["ambiguous chord fingerings"] += 1
        notes.extend(group)

    # Merge tied notes into the note they continue
    notes.sort(key=lambda n: (n["time"], n["pitch"]))
    merged = []
    open_ties = {}
    for n in notes:
        tie_key = (n["voice"], n["pitch"])
        prev = open_ties.pop(tie_key, None)
        if prev is not None and abs(prev["time"] + prev["length"] - n["time"]) < 1e-6:
            prev["length"] += n["length"]
            if n["tied"]:
                open_ties[tie_key] = prev
            continue
        merged.append(n)
        if n["tied"]:
            open_ties[tie_key] = n

    lines = []
    for i, n in enumerate(merged):
        if n["staff"] in ("upper", "lower"):
            hand = 0 if n["staff"] == "upper" else 1
        else:
            hand = 0 if n["pitch"] >= 60 else 1
        finger = n["finger"]
        if finger and not 1 <= finger <= 5:
            stats["invalid fingers"] += 1
            finger = 0
        if hand == 1:
            finger = -finger
        onset = n["time"] * WHOLE_NOTE_SECONDS
        offset = (n["time"] + n["length"]) * WHOLE_NOTE_SECONDS
        lines.append(
            f"{i}\t{onset:.4f}\t{offset:.4f}\t{spelled(n['pitch'])}\t64\t64\t{hand}\t{finger}"
        )
        stats["notes"] += 1
        if finger:
            stats["fingered"] += 1
        if n["staff"] not in ("upper", "lower"):
            stats["unknown staff"] += 1
    return lines, stats


def main():
    log_dir, out_dir = Path(sys.argv[1]), Path(sys.argv[2])
    out_dir.mkdir(parents=True, exist_ok=True)
    totals = defaultdict(int)
    for log in sorted(log_dir.glob("*.log")):
        name = log.name.removeprefix("clementi-op42-lyt-").removesuffix(".ily.log")
        lines, stats = convert(log)
        if not stats["fingered"]:
            continue
        header = (
            "//Clementi, Introduction to the Art of Playing on the Piano Forte, Op. 42"
            f" - {name}\n//Source: Mutopia Project, CC BY-SA 4.0. See README.md.\n"
        )
        (out_dir / f"{name}_fingering.txt").write_text(header + "\n".join(lines) + "\n")
        for k, v in stats.items():
            totals[k] += v
        totals["files"] += 1
    for k, v in sorted(totals.items()):
        print(f"{k}: {v}")


if __name__ == "__main__":
    main()
