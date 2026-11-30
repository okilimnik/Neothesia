//! Benchmark of passages with well-established ("textbook") fingerings.
//!
//! Run with `cargo test -p midi-file fingering_benchmark -- --nocapture` to see the
//! per-category match rate. The test fails if the overall match rate drops below
//! [`MIN_MATCH_RATE`], so changes to the cost model can't silently make things worse.

use super::{Hand, HandNote, Weights, finger_hand, finger_hand_with};

/// Overall match rate the algorithm must keep, in percent.
const MIN_MATCH_RATE: f32 = 91.0;

pub(super) struct Case {
    category: &'static str,
    name: String,
    hand: Hand,
    notes: Vec<HandNote>,
    /// Expected finger per note; `None` = not scored (ambiguous, e.g. passage ends).
    expected: Vec<Option<u8>>,
}

/// Evenly spaced legato notes.
fn legato(pitches: &[u8], step: f32) -> Vec<HandNote> {
    pitches
        .iter()
        .enumerate()
        .map(|(i, p)| HandNote {
            start: i as f32 * step,
            end: (i + 1) as f32 * step,
            pitch: *p,
        })
        .collect()
}

/// Two octaves up and back down. `first` is the finger on the starting tonic and
/// `pattern` the fingers for the next seven notes, repeated for each octave.
/// The starting note, the top note and the final note are not scored.
fn scale_case(name: &str, tonic: u8, hand: Hand, first: u8, pattern: [u8; 7]) -> Case {
    const MAJOR: [u8; 7] = [2, 2, 1, 2, 2, 2, 1];

    let mut up = vec![tonic];
    for octave_step in MAJOR.iter().chain(MAJOR.iter()) {
        up.push(up.last().unwrap() + octave_step);
    }
    let mut fingers_up: Vec<Option<u8>> = vec![None];
    fingers_up.extend(pattern.iter().chain(pattern.iter()).map(|f| Some(*f)));
    // Top note: turning point, the finger depends on what follows
    *fingers_up.last_mut().unwrap() = None;

    let pitches: Vec<u8> = up.iter().chain(up.iter().rev().skip(1)).copied().collect();
    let mut expected: Vec<Option<u8>> = fingers_up
        .iter()
        .chain(fingers_up.iter().rev().skip(1))
        .copied()
        .collect();
    *expected.last_mut().unwrap() = None;
    let _ = first; // Documented for reference; the starting note isn't scored

    Case {
        category: "scales",
        name: format!("{name} major {hand:?}"),
        hand,
        notes: legato(&pitches, 0.2),
        expected,
    }
}

fn arpeggio_case(name: &str, tonic: u8, hand: Hand, fingers: [u8; 7]) -> Case {
    let up: Vec<u8> = [0, 4, 7, 12, 16, 19, 24]
        .iter()
        .map(|i| tonic + i)
        .collect();
    let pitches: Vec<u8> = up.iter().chain(up.iter().rev().skip(1)).copied().collect();
    let mut f: Vec<Option<u8>> = fingers.iter().map(|f| Some(*f)).collect();
    f[0] = None;
    f[6] = None;
    let mut expected: Vec<Option<u8>> = f.iter().chain(f.iter().rev().skip(1)).copied().collect();
    *expected.last_mut().unwrap() = None;
    Case {
        category: "arpeggios",
        name: format!("{name} major arpeggio {hand:?}"),
        hand,
        notes: legato(&pitches, 0.2),
        expected,
    }
}

fn exact_case(
    category: &'static str,
    name: &str,
    hand: Hand,
    pitches: &[u8],
    step: f32,
    fingers: &[u8],
) -> Case {
    assert_eq!(pitches.len(), fingers.len(), "{name}");
    Case {
        category,
        name: name.into(),
        hand,
        notes: legato(pitches, step),
        expected: fingers.iter().map(|f| Some(*f)).collect(),
    }
}

/// (name, tonic pitch class, RH first finger + pattern, LH first finger + pattern)
type ScaleFingering = (&'static str, u8, (u8, [u8; 7]), (u8, [u8; 7]));

pub(super) fn cases() -> Vec<Case> {
    use Hand::*;

    #[rustfmt::skip]
    let scales: [ScaleFingering; 12] = [
        ("C",  0,  (1, [2, 3, 1, 2, 3, 4, 1]), (5, [4, 3, 2, 1, 3, 2, 1])),
        ("G",  7,  (1, [2, 3, 1, 2, 3, 4, 1]), (5, [4, 3, 2, 1, 3, 2, 1])),
        ("D",  2,  (1, [2, 3, 1, 2, 3, 4, 1]), (5, [4, 3, 2, 1, 3, 2, 1])),
        ("A",  9,  (1, [2, 3, 1, 2, 3, 4, 1]), (5, [4, 3, 2, 1, 3, 2, 1])),
        ("E",  4,  (1, [2, 3, 1, 2, 3, 4, 1]), (5, [4, 3, 2, 1, 3, 2, 1])),
        ("B",  11, (1, [2, 3, 1, 2, 3, 4, 1]), (4, [3, 2, 1, 4, 3, 2, 1])),
        ("F",  5,  (1, [2, 3, 4, 1, 2, 3, 1]), (5, [4, 3, 2, 1, 3, 2, 1])),
        ("Bb", 10, (4, [1, 2, 3, 1, 2, 3, 4]), (3, [2, 1, 4, 3, 2, 1, 3])),
        ("Eb", 3,  (3, [1, 2, 3, 4, 1, 2, 3]), (3, [2, 1, 4, 3, 2, 1, 3])),
        ("Ab", 8,  (3, [4, 1, 2, 3, 1, 2, 3]), (3, [2, 1, 4, 3, 2, 1, 3])),
        ("Db", 1,  (2, [3, 1, 2, 3, 4, 1, 2]), (3, [2, 1, 4, 3, 2, 1, 3])),
        ("F#", 6,  (2, [3, 4, 1, 2, 3, 1, 2]), (4, [3, 2, 1, 3, 2, 1, 4])),
    ];

    let mut cases = Vec::new();
    for (name, pc, (rf, rp), (lf, lp)) in scales {
        cases.push(scale_case(name, 60 + pc, Right, rf, rp));
        cases.push(scale_case(name, 36 + pc, Left, lf, lp));
    }

    for (name, tonic) in [("C", 60), ("G", 55), ("F", 53)] {
        cases.push(arpeggio_case(name, tonic, Right, [1, 2, 3, 1, 2, 3, 5]));
        cases.push(arpeggio_case(name, tonic - 24, Left, [5, 4, 2, 1, 4, 2, 1]));
    }

    let alberti_c: Vec<u8> = [48, 55, 52, 55].repeat(4);
    let alberti_f: Vec<u8> = [41, 48, 45, 48].repeat(4);
    let alberti_fingers: Vec<u8> = [5, 1, 3, 1].repeat(4);
    cases.push(exact_case(
        "patterns",
        "Alberti bass C",
        Left,
        &alberti_c,
        0.2,
        &alberti_fingers,
    ));
    cases.push(exact_case(
        "patterns",
        "Alberti bass F",
        Left,
        &alberti_f,
        0.2,
        &alberti_fingers,
    ));

    cases.push(exact_case(
        "patterns",
        "Ode to Joy",
        Right,
        &[64, 64, 65, 67, 67, 65, 64, 62, 60, 60, 62, 64, 64, 62, 62],
        0.4,
        &[3, 3, 4, 5, 5, 4, 3, 2, 1, 1, 2, 3, 3, 2, 2],
    ));
    cases.push(exact_case(
        "patterns",
        "Five-finger position",
        Left,
        &[48, 50, 52, 53, 55, 53, 52, 50, 48],
        0.3,
        &[5, 4, 3, 2, 1, 2, 3, 4, 5],
    ));

    cases
}

/// `(matching, scored)` notes over all cases.
pub(super) fn score_with(cases: &[Case], weights: &Weights) -> (usize, usize) {
    let (mut hit, mut scored) = (0, 0);
    for case in cases {
        let got = finger_hand_with(&case.notes, case.hand, weights);
        for (g, e) in got.iter().zip(&case.expected) {
            if let Some(e) = e {
                scored += 1;
                hit += usize::from(*g == Some(*e));
            }
        }
    }
    (hit, scored)
}

#[test]
fn fingering_benchmark() {
    let mut by_category: Vec<(&str, usize, usize)> = Vec::new();
    let (mut total_hit, mut total) = (0, 0);

    for case in cases() {
        let got = finger_hand(&case.notes, case.hand);
        let (mut hit, mut scored) = (0, 0);
        for (g, e) in got.iter().zip(&case.expected) {
            if let Some(e) = e {
                scored += 1;
                if *g == Some(*e) {
                    hit += 1;
                }
            }
        }
        if hit < scored {
            let fmt = |v: &[Option<u8>]| {
                v.iter()
                    .map(|f| f.map_or("-".into(), |f| f.to_string()))
                    .collect::<Vec<_>>()
                    .join("")
            };
            eprintln!(
                "  {:<28} {hit:>2}/{scored:<2}  expected {}  got {}",
                case.name,
                fmt(&case.expected),
                fmt(&got)
            );
        }

        match by_category.iter_mut().find(|c| c.0 == case.category) {
            Some(c) => {
                c.1 += hit;
                c.2 += scored;
            }
            None => by_category.push((case.category, hit, scored)),
        }
        total_hit += hit;
        total += scored;
    }

    for (category, hit, scored) in &by_category {
        eprintln!(
            "{category:<10} {:5.1}% ({hit}/{scored})",
            *hit as f32 * 100.0 / *scored as f32
        );
    }
    let rate = total_hit as f32 * 100.0 / total as f32;
    eprintln!("{:<10} {rate:5.1}% ({total_hit}/{total})", "overall");

    assert!(
        rate >= MIN_MATCH_RATE,
        "match rate {rate:.1}% fell below {MIN_MATCH_RATE}%"
    );
}
