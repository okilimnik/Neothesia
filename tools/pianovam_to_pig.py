#!/usr/bin/env python3
"""Convert PianoVAM fingering TSVs (Fingering/ or Fingering_GT/) to the PIG format.

Usage: pianovam_to_pig.py <input dir> <output dir>

PianoVAM (https://huggingface.co/datasets/PianoVAM/PianoVAM_v1) is CC BY-NC 4.0:
use the converted files locally for evaluation; don't commit them.
Note ends use `key_offset`, when the finger physically releases the key.
"""

import csv
import sys
from pathlib import Path

NAMES = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"]


def main():
    src, dst = Path(sys.argv[1]), Path(sys.argv[2])
    dst.mkdir(parents=True, exist_ok=True)
    total = labelled = 0
    for tsv in sorted(src.glob("*.tsv")):
        lines = []
        with tsv.open() as f:
            for i, row in enumerate(csv.DictReader(f, delimiter="\t")):
                note = int(row["note"])
                hand = {"R": 0, "L": 1}.get(row["hand"])
                finger = int(row["finger"]) if row["finger"].isdigit() else 0
                if hand is None:
                    # No label: guess the hand from pitch so the note still gets played
                    hand, finger = (0 if note >= 60 else 1), 0
                total += 1
                labelled += finger != 0
                if hand == 1:
                    finger = -finger
                pitch = f"{NAMES[note % 12]}{note // 12 - 1}"
                lines.append(
                    f"{i}\t{float(row['onset']):.4f}\t{float(row['key_offset']):.4f}\t"
                    f"{pitch}\t{row['velocity']}\t64\t{hand}\t{finger}"
                )
        (dst / f"{tsv.stem}_fingering.txt").write_text("\n".join(lines) + "\n")
    print(f"{total} notes, {labelled} with a finger")


if __name__ == "__main__":
    main()
