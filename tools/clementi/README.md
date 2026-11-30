# Clementi Op. 42 fingering extraction

Builds `midi-file/tests/fingering-data/clementi-op42` from the Mutopia Project's
LilyPond sources.

Requirements: LilyPond 2.24+ (`brew install lilypond`), Python 3.

```sh
# 1. Fetch the sources (the lys folder of the Mutopia piece)
git clone --depth 1 --filter=blob:none --sparse https://github.com/MutopiaProject/MutopiaProject
cd MutopiaProject && git sparse-checkout set ftp/ClementiM/O42/clementi-op42/clementi-op42-lys
cd ftp/ClementiM/O42/clementi-op42/clementi-op42-lys/ilys

# 2. Update the 2.16 syntax, and replace one layout helper that uses a removed
#    function (`centermarkup` in definitions.ily) with
#    `centermarkup = { \once \override TextScript.self-alignment-X = #CENTER }`
convert-ly -e -d *.ily

# 3. Dump notes and fingerings of every lesson
mkdir -p /tmp/clementi-logs
for f in clementi-op42-lyt-*.ily; do
  lilypond -dinclude-settings=<neothesia>/tools/clementi/dump-fingering.ily \
    -o /tmp/clementi-out/$f $f > /dev/null 2> /tmp/clementi-logs/$f.log
done

# 4. Convert to PIG format
python3 <neothesia>/tools/clementi/convert.py /tmp/clementi-logs \
  <neothesia>/midi-file/tests/fingering-data/clementi-op42
```

`dump-fingering.ily` adds a Voice engraver that logs every note (time, pitch, length,
tie) and fingering; `convert.py` assigns fingerings to notes, merges ties and writes
one file per lesson.
