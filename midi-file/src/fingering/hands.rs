//! Splitting the notes of a single track between the two hands.
//!
//! Notes starting together are grouped into events. For each event we choose a split
//! point in its sorted pitches (everything below goes to the left hand), and a
//! Viterbi search picks the cheapest sequence of splits. Costs: a hand spanning more
//! than it can reach or playing more than five notes, a hand jumping away from where
//! it last played (cheaper after a pause), each hand straying into the other's
//! register, the hands crossing, and passing a line to the other hand when the hand
//! playing it could reach the next notes.
//!
//! Hand positions depend on the whole path, so each Viterbi state carries the last
//! position of each hand along its best path (a common approximation).

use super::{CHORD_WINDOW, Hand, HandNote};

/// Weights of the hand-splitting cost model. Defaults were fitted on the Clementi
/// Op. 42 set (`tune_hand_weights`), keeping `max_span` at an octave; `switch` was
/// picked by hand on Clementi and PianoVAM.
#[derive(Debug, Clone, PartialEq)]
pub struct HandWeights {
    /// Per semitone a hand's centre moves between the notes it plays
    pub movement: f32,
    /// Seconds over which the movement cost halves (a pause allows repositioning)
    pub movement_relax: f32,
    /// Per semitone a hand spans beyond `max_span`
    pub span: f32,
    /// Widest comfortable span of one hand, in semitones
    pub max_span: f32,
    /// Per semitone the left hand's centre is above `left_home`, or the right hand's
    /// below `right_home`
    pub register: f32,
    pub left_home: f32,
    pub right_home: f32,
    /// Per semitone the left hand ends up above the right hand
    pub crossing: f32,
    /// Passing a line to the other hand although the hand that just played could
    /// reach the next notes within `max_span`
    pub switch: f32,
}

impl HandWeights {
    pub const DEFAULT: Self = Self {
        movement: 0.5,
        movement_relax: 3.0,
        span: 5.0,
        max_span: 12.0,
        register: 1.5,
        left_home: 64.0,
        right_home: 60.0,
        crossing: 3.0,
        switch: 2.0,
    };
}

impl HandWeights {
    pub const NAMES: [&str; 9] = [
        "movement",
        "movement_relax",
        "span",
        "max_span",
        "register",
        "left_home",
        "right_home",
        "crossing",
        "switch",
    ];

    pub fn values(&self) -> [f32; 9] {
        [
            self.movement,
            self.movement_relax,
            self.span,
            self.max_span,
            self.register,
            self.left_home,
            self.right_home,
            self.crossing,
            self.switch,
        ]
    }

    pub fn from_values(v: [f32; 9]) -> Self {
        Self {
            movement: v[0],
            movement_relax: v[1],
            span: v[2],
            max_span: v[3],
            register: v[4],
            left_home: v[5],
            right_home: v[6],
            crossing: v[7],
            switch: v[8],
        }
    }
}

impl Default for HandWeights {
    fn default() -> Self {
        Self::DEFAULT
    }
}

struct Event {
    start: f32,
    /// End time per note, in the same order as `pitches`
    ends: Vec<f32>,
    /// Sorted ascending
    pitches: Vec<u8>,
    /// Input note indices, in the same order as `pitches`
    notes: Vec<usize>,
}

#[derive(Clone, Copy)]
struct Position {
    centre: f32,
    /// Lowest and highest pitch it last played
    low: u8,
    high: u8,
    /// When the hand releases the notes it last played
    released: f32,
}

#[derive(Clone)]
struct State {
    cost: f32,
    back: usize,
    left: Option<Position>,
    right: Option<Position>,
    /// The hand that played the last event, if it played it alone
    last: Option<Hand>,
}

fn build_events(notes: &[HandNote]) -> Vec<Event> {
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by(|a, b| {
        notes[*a]
            .start
            .total_cmp(&notes[*b].start)
            .then(notes[*a].pitch.cmp(&notes[*b].pitch))
    });

    let window = CHORD_WINDOW.as_secs_f32();
    let mut events = Vec::new();
    let mut i = 0;
    while i < order.len() {
        let start = notes[order[i]].start;
        let mut j = i;
        while j < order.len() && notes[order[j]].start - start <= window {
            j += 1;
        }
        let mut group: Vec<usize> = order[i..j].to_vec();
        group.sort_by_key(|n| notes[*n].pitch);
        events.push(Event {
            start,
            ends: group.iter().map(|n| notes[*n].end).collect(),
            pitches: group.iter().map(|n| notes[*n].pitch).collect(),
            notes: group,
        });
        i = j;
    }
    events
}

fn centre(pitches: &[u8]) -> f32 {
    (pitches[0] as f32 + *pitches.last().unwrap() as f32) / 2.0
}

fn span_cost(pitches: &[u8], w: &HandWeights) -> f32 {
    if pitches.is_empty() {
        return 0.0;
    }
    let span = (pitches.last().unwrap() - pitches[0]) as f32;
    (span - w.max_span).max(0.0) * w.span
}

fn movement_cost(prev: Option<Position>, pitches: &[u8], time: f32, w: &HandWeights) -> f32 {
    match (prev, pitches.is_empty()) {
        (Some(prev), false) => {
            let distance = (centre(pitches) - prev.centre).abs();
            // A hand still holding notes isn't free to reposition
            let pause = (time - prev.released).max(0.0);
            distance * w.movement / (1.0 + pause / w.movement_relax)
        }
        _ => 0.0,
    }
}

fn moved(prev: Option<Position>, pitches: &[u8], ends: &[f32]) -> Option<Position> {
    if pitches.is_empty() {
        prev
    } else {
        Some(Position {
            centre: centre(pitches),
            low: pitches[0],
            high: *pitches.last().unwrap(),
            released: ends.iter().copied().fold(f32::MIN, f32::max),
        })
    }
}

/// Assign each note to a hand.
pub fn split_hands(notes: &[HandNote]) -> Vec<Hand> {
    split_hands_with(notes, &HandWeights::DEFAULT)
}

/// [`split_hands`] with custom weights, for tuning.
pub fn split_hands_with(notes: &[HandNote], w: &HandWeights) -> Vec<Hand> {
    let mut hands = vec![Hand::Right; notes.len()];
    let events = build_events(notes);
    if events.is_empty() {
        return hands;
    }

    // states[i][s]: best path ending with split `s` at event `i`
    let mut states: Vec<Vec<State>> = Vec::with_capacity(events.len());
    for (i, event) in events.iter().enumerate() {
        let k = event.pitches.len();
        let mut row = Vec::with_capacity(k + 1);
        for s in 0..=k {
            let (left, right) = event.pitches.split_at(s);
            let (left_ends, right_ends) = event.ends.split_at(s);
            if left.len() > 5 || right.len() > 5 {
                // Too many notes for a hand: allowed only if there's no other choice
                // (more than ten notes at once), at a high cost.
                if k <= 10 {
                    row.push(State {
                        cost: f32::INFINITY,
                        back: 0,
                        left: None,
                        right: None,
                        last: None,
                    });
                    continue;
                }
            }

            let mut local = span_cost(left, w) + span_cost(right, w);
            if !left.is_empty() {
                local += (centre(left) - w.left_home).max(0.0) * w.register;
            }
            if !right.is_empty() {
                local += (w.right_home - centre(right)).max(0.0) * w.register;
            }

            let candidates: Vec<(usize, State)> = if i == 0 {
                vec![(
                    0,
                    State {
                        cost: 0.0,
                        back: 0,
                        left: None,
                        right: None,
                        last: None,
                    },
                )]
            } else {
                states[i - 1]
                    .iter()
                    .enumerate()
                    .filter(|(_, st)| st.cost.is_finite())
                    .map(|(j, st)| (j, st.clone()))
                    .collect()
            };

            let hand = match (left.is_empty(), right.is_empty()) {
                (false, true) => Some(Hand::Left),
                (true, false) => Some(Hand::Right),
                _ => None,
            };
            let mut best = State {
                cost: f32::INFINITY,
                back: 0,
                left: None,
                right: None,
                last: None,
            };
            for (
                j,
                State {
                    cost: prev_cost,
                    left: prev_left,
                    right: prev_right,
                    last: prev_last,
                    ..
                },
            ) in candidates
            {
                let new_left = moved(prev_left, left, left_ends);
                let new_right = moved(prev_right, right, right_ends);
                let mut cost = prev_cost
                    + local
                    + movement_cost(prev_left, left, event.start, w)
                    + movement_cost(prev_right, right, event.start, w);
                if let (Some(l), Some(r)) = (new_left, new_right) {
                    cost += (l.centre - r.centre).max(0.0) * w.crossing;
                }
                // A single line handed over to the other hand, although the hand
                // that just played could have reached it
                if let (Some(hand), Some(prev)) = (hand, prev_last)
                    && hand != prev
                {
                    let prev_pos = if prev == Hand::Left {
                        prev_left
                    } else {
                        prev_right
                    };
                    if let Some(p) = prev_pos {
                        let low = p.low.min(event.pitches[0]);
                        let high = p.high.max(*event.pitches.last().unwrap());
                        if ((high - low) as f32) <= w.max_span {
                            cost += w.switch;
                        }
                    }
                }
                if cost < best.cost {
                    best = State {
                        cost,
                        back: j,
                        left: new_left,
                        right: new_right,
                        last: hand,
                    };
                }
            }
            row.push(best);
        }
        states.push(row);
    }

    let last = states.last().unwrap();
    let mut s = (0..last.len())
        .min_by(|a, b| last[*a].cost.total_cmp(&last[*b].cost))
        .unwrap();
    for i in (0..events.len()).rev() {
        for (idx, &n) in events[i].notes.iter().enumerate() {
            hands[n] = if idx < s { Hand::Left } else { Hand::Right };
        }
        s = states[i][s].back;
    }
    hands
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingering::pig;

    fn load_clementi() -> Vec<Vec<pig::PigNote>> {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fingering-data/clementi-op42"
        );
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "txt"))
            .collect();
        paths.sort();
        paths
            .iter()
            .map(|p| pig::parse(&std::fs::read_to_string(p).unwrap()).unwrap())
            .collect()
    }

    /// `(correct, total)` notes for a hand-splitting method.
    fn accuracy(
        pieces: &[Vec<pig::PigNote>],
        split: impl Fn(&[HandNote]) -> Vec<Hand>,
    ) -> (usize, usize) {
        let (mut correct, mut total) = (0, 0);
        for piece in pieces {
            let input: Vec<HandNote> = piece.iter().map(|n| n.note).collect();
            for (n, hand) in piece.iter().zip(split(&input)) {
                total += 1;
                correct += usize::from(n.hand == hand);
            }
        }
        (correct, total)
    }

    fn middle_c(notes: &[HandNote]) -> Vec<Hand> {
        notes
            .iter()
            .map(|n| {
                if n.pitch >= 60 {
                    Hand::Right
                } else {
                    Hand::Left
                }
            })
            .collect()
    }

    fn pct((a, b): (usize, usize)) -> f32 {
        a as f32 * 100.0 / b as f32
    }

    #[test]
    fn hand_split_benchmark() {
        const MIN_ACCURACY: f32 = 95.0;
        let pieces = load_clementi();
        let baseline = pct(accuracy(&pieces, middle_c));
        let ours = pct(accuracy(&pieces, split_hands));
        eprintln!("hand split: middle C {baseline:.1}%, ours {ours:.1}%");
        assert!(ours >= MIN_ACCURACY);
    }

    /// Fit [`HandWeights`] by coordinate descent on the even-numbered Clementi pieces,
    /// reporting the odd-numbered ones as held out:
    /// `cargo test --release -p midi-file tune_hand_weights -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn tune_hand_weights() {
        let pieces = load_clementi();
        let train: Vec<_> = pieces.iter().step_by(2).cloned().collect();
        let test: Vec<_> = pieces.iter().skip(1).step_by(2).cloned().collect();
        let score = |set: &[Vec<pig::PigNote>], v: [f32; 9]| {
            let w = HandWeights::from_values(v);
            pct(accuracy(set, |n| split_hands_with(n, &w)))
        };

        let mut values = HandWeights::DEFAULT.values();
        let mut best = score(&train, values);
        eprintln!(
            "default: train {best:.2}  held-out {:.2}  (middle C: train {:.2}, held-out {:.2})",
            score(&test, values),
            pct(accuracy(&train, middle_c)),
            pct(accuracy(&test, middle_c))
        );
        for round in 1..=4 {
            let mut improved = false;
            for i in 0..values.len() {
                let current = values[i];
                // Home pitches move additively, other weights multiplicatively
                let candidates: Vec<f32> = if matches!(i, 3 | 5 | 6) {
                    [-4.0, -2.0, -1.0, 1.0, 2.0, 4.0]
                        .iter()
                        .map(|d| current + d)
                        .collect()
                } else {
                    [0.0, 0.5, 0.75, 1.33, 2.0, 3.0]
                        .iter()
                        .map(|m| current * m)
                        .collect()
                };
                let results: Vec<(f32, f32)> = std::thread::scope(|s| {
                    let handles: Vec<_> = candidates
                        .iter()
                        .map(|&c| {
                            let mut trial = values;
                            trial[i] = c;
                            let train = &train;
                            let score = &score;
                            s.spawn(move || (c, score(train, trial)))
                        })
                        .collect();
                    handles.into_iter().map(|h| h.join().unwrap()).collect()
                });
                let (c, sc) = results
                    .into_iter()
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap();
                if sc > best + 0.02 {
                    eprintln!(
                        "round {round}: {} {current} -> {c}  ({best:.2} -> {sc:.2}, held-out {:.2})",
                        HandWeights::NAMES[i],
                        score(&test, {
                            let mut t = values;
                            t[i] = c;
                            t
                        })
                    );
                    values[i] = c;
                    best = sc;
                    improved = true;
                }
            }
            if !improved {
                break;
            }
        }
        eprintln!(
            "tuned: train {best:.2}  held-out {:.2}",
            score(&test, values)
        );
        for (name, v) in HandWeights::NAMES.iter().zip(values) {
            eprintln!("    {name}: {v:?},");
        }
    }

    /// Fingering with hands from the splitter: a note counts only if both its hand
    /// and its finger are right.
    #[test]
    fn end_to_end_fingering() {
        let pieces = load_clementi();
        let run = |split: &dyn Fn(&[HandNote]) -> Vec<Hand>| {
            let (mut hit, mut scored) = (0, 0);
            for piece in &pieces {
                let input: Vec<HandNote> = piece.iter().map(|n| n.note).collect();
                let hands = split(&input);
                let mut fingers = vec![None; piece.len()];
                for hand in [Hand::Left, Hand::Right] {
                    let idx: Vec<usize> = (0..piece.len()).filter(|i| hands[*i] == hand).collect();
                    let part: Vec<HandNote> = idx.iter().map(|i| input[*i]).collect();
                    for (i, f) in idx.iter().zip(crate::fingering::finger_hand(&part, hand)) {
                        fingers[*i] = f;
                    }
                }
                for (i, n) in piece.iter().enumerate() {
                    if let Some(expected) = n.finger {
                        scored += 1;
                        hit += usize::from(hands[i] == n.hand && fingers[i] == Some(expected));
                    }
                }
            }
            pct((hit, scored))
        };
        let true_hands = {
            let (mut hit, mut scored) = (0, 0);
            for piece in &pieces {
                let (h, s) = pig::score(piece);
                hit += h;
                scored += s;
            }
            pct((hit, scored))
        };
        eprintln!(
            "fingering with true hands {true_hands:.1}%, split hands {:.1}%, middle C {:.1}%",
            run(&split_hands),
            run(&middle_c)
        );
    }

    /// Hand accuracy on recorded performances (PianoVAM, CC BY-NC, local only), over
    /// notes with a real hand label:
    /// `PIANOVAM_AUTO=<dir> cargo test --release -p midi-file pianovam_hand_split -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn pianovam_hand_split() {
        let dir = std::env::var("PIANOVAM_AUTO").expect("set PIANOVAM_AUTO");
        let pieces: Vec<Vec<pig::PigNote>> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "txt"))
            .map(|p| pig::parse(&std::fs::read_to_string(p).unwrap()).unwrap())
            .collect();
        let labelled_accuracy = |split: &dyn Fn(&[HandNote]) -> Vec<Hand>| {
            let (mut correct, mut total) = (0, 0);
            for piece in &pieces {
                let input: Vec<HandNote> = piece.iter().map(|n| n.note).collect();
                for (n, hand) in piece.iter().zip(split(&input)) {
                    if n.finger.is_some() {
                        total += 1;
                        correct += usize::from(n.hand == hand);
                    }
                }
            }
            pct((correct, total))
        };
        eprintln!(
            "PianoVAM hand split: middle C {:.1}%, ours {:.1}%",
            labelled_accuracy(&middle_c),
            labelled_accuracy(&split_hands)
        );
    }

    #[test]
    fn melody_over_bass() {
        // Bass C3 held under a melody that dips just below middle C (where a fixed
        // middle-C split goes wrong): all melody notes stay in the right hand.
        let mut notes = vec![HandNote {
            start: 0.0,
            end: 2.0,
            pitch: 48,
        }];
        for (i, p) in [64, 62, 60, 59, 60, 59, 60, 62].iter().enumerate() {
            notes.push(HandNote {
                start: i as f32 * 0.25,
                end: (i + 1) as f32 * 0.25,
                pitch: *p,
            });
        }
        let hands = split_hands(&notes);
        assert_eq!(hands[0], Hand::Left);
        assert!(hands[1..].iter().all(|h| *h == Hand::Right), "{hands:?}");
    }

    #[test]
    fn melody_stays_in_one_hand() {
        // Ode to Joy in C position (C4-G4), one note per beat: without a cost for
        // switching hands, D4 and C4 went to the left hand.
        let melody = [
            64, 64, 65, 67, 67, 65, 64, 62, 60, 60, 62, 64, 64, 62, 62, 64, 64, 65, 67, 67, 65, 64,
            62, 60, 60, 62, 64, 62, 60, 60,
        ];
        let notes: Vec<HandNote> = melody
            .iter()
            .enumerate()
            .map(|(i, p)| HandNote {
                start: i as f32,
                end: i as f32 + 0.92,
                pitch: *p,
            })
            .collect();
        let hands = split_hands(&notes);
        assert!(hands.iter().all(|h| *h == Hand::Right), "{hands:?}");
    }
}
