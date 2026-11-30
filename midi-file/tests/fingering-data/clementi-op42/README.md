# Clementi Op. 42 fingering benchmark

Editor fingerings from Muzio Clementi, *Introduction to the Art of Playing on the
Piano Forte*, Op. 42 (1801): 77 lessons and preludes, 21,660 notes, of which 9,978
carry a fingering.

Source: the [Mutopia Project](https://www.mutopiaproject.org/cgibin/piece-info.cgi?id=1938)
edition typeset by Javier Ruiz-Alma (2014), licensed under
[Creative Commons Attribution-ShareAlike 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
These files are an adaptation of that edition (notes and fingerings extracted from the
LilyPond sources) and are distributed under the same licence.

## Format

PIG dataset format, one note per line:
`id onset offset pitch onset_vel offset_vel hand finger`

- `hand`: 0 = right hand (upper staff), 1 = left hand (lower staff)
- `finger`: 1-5, negative for the left hand, `0` = no fingering in the edition
  (the note is played but not scored)
- Times assume quarter note = 100 bpm, since the sources' tempo marks aren't
  extracted, and note lengths are the notated ones. Timing-based rules (detached
  notes, tempo) are therefore barely exercised by this set.

## Caveats

- Grace notes are omitted.
- Where a single note has several fingers (substitutions), the first is kept.
- 48 chords whose fingering couldn't be matched to their notes, and a few fingerings
  in an unrecognised form, are left unscored.
- Hands follow the staff, so passages crossing between staves are attributed to the
  wrong hand.

Regenerate with the tools in `tools/clementi/` (see its README).
