//! Reading fingering files in the PIG dataset format
//! (Nakamura et al. 2020, https://beam.kisarazu.ac.jp/research/PianoFingeringDataset/),
//! and scoring [`finger_hand`] against them.
//!
//! One note per line, `//` lines are comments:
//! `id onset offset spelled_pitch onset_vel offset_vel channel finger`, where channel 0
//! is the right hand and 1 the left, and finger is e.g. `2`, `-2` (left hand), `3_1`
//! (substitution; the first finger is used) or `0` (no fingering given).

use super::{Hand, HandNote, Weights, finger_hand_with};

#[derive(Debug, Clone, Copy)]
pub struct PigNote {
    pub note: HandNote,
    pub hand: Hand,
    /// `None` when the file gives no fingering for this note.
    pub finger: Option<u8>,
}

fn parse_pitch(spelled: &str) -> Option<u8> {
    let mut chars = spelled.chars().peekable();
    let base: i32 = match chars.next()? {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let mut accidental = 0;
    while let Some(&c) = chars.peek() {
        match c {
            '#' => accidental += 1,
            'b' => accidental -= 1,
            _ => break,
        }
        chars.next();
    }
    let octave: i32 = chars.collect::<String>().parse().ok()?;
    u8::try_from(12 * (octave + 1) + base + accidental).ok()
}

pub fn parse(text: &str) -> Result<Vec<PigNote>, String> {
    let mut notes = Vec::new();
    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        let bad = || format!("line {}: can't parse {line:?}", line_no + 1);
        if cols.len() < 8 {
            return Err(bad());
        }
        let start: f32 = cols[1].parse().map_err(|_| bad())?;
        let end: f32 = cols[2].parse().map_err(|_| bad())?;
        let pitch = parse_pitch(cols[3]).ok_or_else(bad)?;
        let hand = match cols[6] {
            "0" => Hand::Right,
            "1" => Hand::Left,
            _ => return Err(bad()),
        };
        let first_finger = cols[7].split('_').next().unwrap_or("");
        let finger: i32 = first_finger.parse().map_err(|_| bad())?;
        let finger = match finger.unsigned_abs() {
            0 => None,
            f @ 1..=5 => Some(f as u8),
            _ => return Err(bad()),
        };
        notes.push(PigNote {
            note: HandNote { start, end, pitch },
            hand,
            finger,
        });
    }
    Ok(notes)
}

/// Run [`super::finger_hand`] on both hands and count `(matching, fingered)` notes.
/// Notes without a reference fingering are played but not scored.
pub fn score(notes: &[PigNote]) -> (usize, usize) {
    score_with(notes, &Weights::DEFAULT)
}

/// [`score`] with custom cost weights.
pub fn score_with(notes: &[PigNote], weights: &Weights) -> (usize, usize) {
    let (mut hit, mut scored) = (0, 0);
    for hand in [Hand::Right, Hand::Left] {
        let part: Vec<&PigNote> = notes.iter().filter(|n| n.hand == hand).collect();
        let input: Vec<HandNote> = part.iter().map(|n| n.note).collect();
        for (n, ours) in part.iter().zip(finger_hand_with(&input, hand, weights)) {
            if let Some(expected) = n.finger {
                scored += 1;
                if ours == Some(expected) {
                    hit += 1;
                }
            }
        }
    }
    (hit, scored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pig_lines() {
        let notes = parse(
            "//Version: PianoFingering_v170101\n\
             0\t0.0\t0.25\tC4\t64\t80\t0\t1\n\
             1\t0.25\t0.5\tBb3\t64\t80\t1\t-3_1\n\
             2\t0.5\t0.75\tF#4\t64\t80\t0\t0\n",
        )
        .unwrap();
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0].note.pitch, 60);
        assert_eq!(notes[1].note.pitch, 58);
        assert_eq!(notes[1].hand, Hand::Left);
        assert_eq!(notes[1].finger, Some(3));
        assert_eq!(notes[2].note.pitch, 66);
        assert_eq!(notes[2].finger, None);
    }
}

/// Benchmark against the editor fingerings of Clementi's Op. 42 piano method
/// (see `tests/fingering-data/clementi-op42/README.md`). Fails if the match rate
/// drops below the floor. `cargo test -p midi-file clementi -- --nocapture` prints it.
#[test]
fn clementi_benchmark() {
    const MIN_MATCH_RATE: f32 = 69.5;

    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fingering-data/clementi-op42"
    );
    let (mut hit, mut scored) = (0, 0);
    let mut files = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "txt") {
            continue;
        }
        let notes = parse(&std::fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let (h, s) = score(&notes);
        hit += h;
        scored += s;
        files += 1;
    }
    assert!(files > 0, "no fingering files in {dir}");
    let rate = hit as f32 * 100.0 / scored as f32;
    eprintln!("Clementi Op. 42: {rate:.1}% ({hit}/{scored}) over {files} pieces");
    assert!(
        rate >= MIN_MATCH_RATE,
        "match rate {rate:.1}% fell below {MIN_MATCH_RATE}%"
    );
}
