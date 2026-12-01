//! Automatic piano fingering.
//!
//! Standard MIDI files carry no fingering information, so we infer it:
//!
//! 1. Every note is assigned to a hand. When the file has exactly two tracks with
//!    notes, the track with the higher average pitch is the right hand. Otherwise
//!    [`hands::split_hands`] splits the notes between the hands.
//! 2. Per hand, notes are grouped into events (notes starting together form a chord)
//!    and a dynamic program picks the finger assignment with the lowest total cost.
//!    The cost rules are a simplified version of Parncutt et al. (1997), "An
//!    ergonomic model of keyboard fingering for melodic fragments".
//!
//! Fingers are numbered the standard way: 1 = thumb ... 5 = little finger.
//! The left hand is handled by mirroring pitch, so the same rules apply to both hands.

use std::{sync::Arc, time::Duration};

use crate::MidiTrack;

#[cfg(test)]
mod corpus;
pub mod hands;
pub mod pig;
#[cfg(test)]
mod tune;

const DRUM_CHANNEL: u8 = 9;
/// Notes starting within this window are treated as one chord.
const CHORD_WINDOW: Duration = Duration::from_millis(30);

macro_rules! weights {
    ($($(#[doc = $doc:literal])* $name:ident = $default:expr,)*) => {
        /// Weights of the fingering cost model. [`Weights::DEFAULT`] is what the app uses.
        ///
        /// Defaults were fitted with `fingering::tune`: the timing weights on recorded
        /// performances (PianoVAM), the rest on the Clementi Op. 42 editor fingerings
        /// and the textbook corpus. `stretch` stays hand-set.
        #[derive(Debug, Clone, PartialEq)]
        pub struct Weights {
            $($(#[doc = $doc])* pub $name: f32,)*
        }

        impl Weights {
            pub const DEFAULT: Self = Self { $($name: $default,)* };
            pub const NAMES: &[&str] = &[$(stringify!($name)),*];

            pub fn values(&self) -> Vec<f32> {
                vec![$(self.$name),*]
            }

            pub fn from_values(values: &[f32]) -> Self {
                let mut it = values.iter().copied();
                Self { $($name: it.next().expect("too few weights"),)* }
            }
        }

        impl Default for Weights {
            fn default() -> Self {
                Self::DEFAULT
            }
        }
    };
}

weights! {
    /// Per semitone outside the relaxed span, finger pairs with the thumb
    span_thumb = 1.33,
    /// Per semitone outside the relaxed span, other finger pairs
    span_other = 2.0,
    /// Per semitone the thumb travels when crossing
    crossing_distance = 1.0,
    /// Per semitone outside the comfortable span
    stretch = 2.0,
    /// Per semitone outside the practical span
    impractical = 10.0,
    /// Thumb on a black key, regardless of context
    thumb_on_black = 6.0,
    /// Thumb on a black key inside a chord, instead of `thumb_on_black`. Set by hand
    /// on PianoVAM (the melodic 6.0 led to 1-4-1 on one key around chords)
    chord_thumb_on_black = 1.5,
    /// Moving the thumb onto a black key
    thumb_on_black_move = 6.0,
    /// ... coming from a white key
    thumb_on_black_from_white = 6.0,
    /// Little finger onto a black key coming from a white key
    five_on_black_from_white = 2.0,
    /// Using finger 4 or 5
    weak_finger = 0.0,
    /// Finger 3 followed by 4
    three_to_four = 1.0,
    /// ... with 4 on a black key above a white 3
    four_on_black = 0.0,
    /// Base cost of a thumb crossing on one level (white-white, black-black)
    crossing = 2.66,
    /// Factor on `crossing` with the thumb on white and the finger on black
    crossing_thumb_white = 0.5,
    /// Extra for a crossing with the thumb on black and the finger on white
    crossing_thumb_black = 2.0,
    /// Extra for crossing under/over finger 2
    crossing_under_2 = 0.75,
    /// Extra for crossing under/over finger 4
    crossing_under_4 = 4.0,
    /// Per semitone away from a relaxed five-finger position
    natural = 0.1,
    /// Same finger on a fast repeated note
    fast_repeat = 2.0,
    /// Same finger on a different key, detached
    detached_slide = 3.0,
    /// ... per semitone
    detached_slide_per_semitone = 0.6,
    /// Same finger on a different key, legato
    slide = 50.0,
    /// Factor on pairwise costs for detached notes
    detached = 0.3,
    /// Factor on `drift` after a long rest, when the hand can lift and reposition
    rest = 0.75,
    /// Per semitone the hand position moves between single notes
    drift = 0.3,
    /// Per semitone the hand position moves around chords
    chord_drift = 1.0,
    /// A finger moving to another key between chords
    chord_slide = 1.33,
    /// Factor on span costs inside a chord
    chord_span = 1.0,
    /// Same finger on the 1st and 3rd of three notes, different keys
    triple_same_finger = 2.0,
    /// ... per semitone
    triple_same_finger_per_semitone = 0.5,
    /// Half change of hand position over three notes
    position_change_half = 1.0,
    /// Full change of hand position over three notes
    position_change_full = 2.0,
    /// Per semitone of hand-position change over three notes
    position_change_size = 1.0,
    /// Fingers 3, 4 and 5 on three consecutive notes
    three_four_five = 0.5,
    /// Thumb or little finger on a black key followed by a white key
    black_then_white = 6.0,
    /// Seconds of silence after which the hand can lift and reposition freely
    rest_gap = 0.25,
    /// Seconds of gap from which notes count as detached ...
    detached_gap = 0.16,
    /// ... if the gap is also at least this share of the onset-to-onset time
    detached_ratio = 0.25,
    /// Onset-to-onset seconds below which notes count as fast
    fast_ioi = 0.2,
}

/// Comfort table for finger pairs `(lo, hi)` with `lo < hi`, in semitones from the
/// lower-numbered finger to the higher one (right hand):
/// `[MinPrac, MinComf, MinRel, MaxRel, MaxComf, MaxPrac]`.
///
/// Based on Parncutt et al. (1997), with the thumb-crossing limits (negative values)
/// for fingers 3 and 4 widened, since passing the thumb under 3 or 4 across a fourth
/// is routine in arpeggios, and crossing 5 over the thumb ruled out.
fn span_table(lo: u8, hi: u8) -> [i32; 6] {
    match (lo, hi) {
        (1, 2) => [-5, -3, 1, 5, 8, 10],
        (1, 3) => [-7, -5, 3, 7, 10, 12],
        (1, 4) => [-6, -4, 5, 9, 12, 14],
        (1, 5) => [0, 1, 7, 10, 13, 15],
        (2, 3) => [1, 1, 1, 2, 3, 5],
        (2, 4) => [1, 1, 3, 4, 5, 7],
        (2, 5) => [2, 2, 5, 6, 8, 10],
        (3, 4) => [1, 1, 1, 2, 2, 4],
        (3, 5) => [1, 1, 3, 4, 5, 7],
        (4, 5) => [1, 1, 1, 2, 3, 5],
        _ => unreachable!("invalid finger pair {lo}-{hi}"),
    }
}

/// Relaxed position of each finger in semitones from the thumb. Roughly a
/// five-finger position (C D E F G), made symmetric so it suits both hands.
const FINGER_OFFSET: [f32; 5] = [0.0, 2.0, 3.5, 5.0, 7.0];

fn is_black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    Left,
    Right,
}

/// A note in hand-normalised coordinates.
#[derive(Clone, Copy)]
struct Key {
    /// Pitch for the right hand, negated pitch for the left hand,
    /// so that "towards the little finger" is always positive.
    x: i32,
    black: bool,
}

struct Event {
    start: f32,
    end: f32,
    /// Distinct keys, sorted by `x` ascending.
    keys: Vec<Key>,
    /// For each key, the indices of the input notes that sound it.
    members: Vec<Vec<usize>>,
}

/// Cost of a span between two fingers, `s` semitones apart from `lo` to `hi`.
fn span_cost(lo: u8, hi: u8, s: i32, w: &Weights) -> f32 {
    let [min_prac, min_comf, min_rel, max_rel, max_comf, max_prac] = span_table(lo, hi);
    let thumb = lo == 1;
    let per_semitone = if thumb { w.span_thumb } else { w.span_other };

    let mut cost = 0.0;
    if thumb && s <= 0 {
        // Thumb crossing: cost grows with how far the thumb travels, not with the
        // distance from the relaxed span (which would favour crossing under 2).
        cost += (1 - s) as f32 * w.crossing_distance;
    } else if s < min_rel {
        cost += (min_rel - s) as f32 * per_semitone;
    }
    if s > max_rel {
        cost += (s - max_rel) as f32 * per_semitone;
    }
    if s < min_comf {
        cost += (min_comf - s) as f32 * w.stretch;
    }
    if s > max_comf {
        cost += (s - max_comf) as f32 * w.stretch;
    }
    if s < min_prac {
        cost += (min_prac - s) as f32 * w.impractical;
    }
    if s > max_prac {
        cost += (s - max_prac) as f32 * w.impractical;
    }
    cost
}

/// Cost of a finger sitting on a key, independent of context.
fn key_cost(finger: u8, key: Key, w: &Weights) -> f32 {
    let mut cost = 0.0;
    if key.black && finger == 1 {
        cost += w.thumb_on_black;
    }
    cost
}

/// Timing between two consecutive events.
#[derive(Clone, Copy)]
struct Timing {
    /// Onset to onset, seconds.
    ioi: f32,
    /// Release of the first event to onset of the second, seconds (negative = overlap).
    gap: f32,
}

impl Timing {
    fn between(a: &Event, b: &Event) -> Self {
        Self {
            ioi: b.start - a.start,
            gap: b.start - a.end,
        }
    }

    /// Long rest: the hand can reposition freely.
    fn is_rest(self, w: &Weights) -> bool {
        self.gap >= w.rest_gap
    }

    /// Clearly detached (staccato or a short rest): the hand has a moment to move.
    fn is_detached(self, w: &Weights) -> bool {
        self.gap >= w.detached_gap && self.gap >= self.ioi * w.detached_ratio
    }

    /// 1.0 at moderate tempo, rising to 2.0 for very fast passages.
    fn speed(self, w: &Weights) -> f32 {
        (w.fast_ioi / self.ioi.max(0.01)).clamp(1.0, 2.0)
    }
}

/// Cost of moving from finger `fa` on `a` to finger `fb` on `b` (single notes).
fn move_cost(fa: u8, a: Key, fb: u8, b: Key, timing: Timing, w: &Weights) -> f32 {
    let d = b.x - a.x;

    if fa == fb {
        return if d == 0 {
            // Slow repeated notes stay on one finger; fast ones change fingers (3-2-1).
            if timing.ioi < w.fast_ioi {
                w.fast_repeat
            } else {
                0.0
            }
        } else if timing.is_detached(w) {
            // Detached: the hand can simply move with the same finger.
            w.detached_slide + d.abs() as f32 * w.detached_slide_per_semitone
        } else {
            // Legato with the same finger on a different key is essentially impossible.
            w.slide + d.abs() as f32 * 0.5
        };
    }

    let (lo, hi, s) = if fa < fb { (fa, fb, d) } else { (fb, fa, -d) };
    let mut cost = span_cost(lo, hi, s, w) + natural_deviation(lo, hi, s, w);

    // Weak fingers
    if fb == 4 || fb == 5 {
        cost += w.weak_finger;
    }
    // 3 then 4 is awkward, and worse with 4 on a black key above a white 3
    if fa == 3 && fb == 4 {
        cost += w.three_to_four;
        if b.black && !a.black {
            cost += w.four_on_black;
        }
    }
    // Thumb on black key, worse when coming from a white key
    if fb == 1 && b.black {
        cost += w.thumb_on_black_move;
        if !a.black {
            cost += w.thumb_on_black_from_white;
        }
    }
    // Little finger on black key coming from white
    if fb == 5 && b.black && !a.black {
        cost += w.five_on_black_from_white;
    }
    // Thumb crossings (thumb under / finger over), after Parncutt's thumb-passing rule:
    // cheapest with the thumb on a white key and the other finger on a black key
    // (the basis of black-key scale fingerings), worst with the thumb on a black key.
    // Crossing with finger 2 makes for many small position changes, so it costs a
    // little extra. Crossings get harder at speed.
    if lo == 1 && s < 0 {
        let (thumb, other) = if fa == 1 { (a, b) } else { (b, a) };
        let mut crossing = match (thumb.black, other.black) {
            (false, true) => w.crossing * w.crossing_thumb_white,
            (true, false) => w.crossing + w.crossing_thumb_black,
            _ => w.crossing,
        };
        // Under 3 is the natural crossing. Under 2 gives many small position
        // changes; under 4 the thumb has to reach further under the hand.
        crossing += match hi {
            2 => w.crossing_under_2,
            4 => w.crossing_under_4,
            _ => 0.0,
        };
        cost += crossing * timing.speed(w);
    }

    if timing.is_detached(w) {
        cost *= w.detached;
    }
    cost
}

/// Parncutt's three-note rules for consecutive single notes `a`, `b`, `c`.
fn triple_cost(fa: u8, a: Key, fb: u8, b: Key, fc: u8, c: Key, w: &Weights) -> f32 {
    let d = c.x - a.x;
    let mut cost = 0.0;

    if fa == fc {
        // Same finger on the 1st and 3rd note, different keys: the hand has moved.
        if d != 0 {
            cost += w.triple_same_finger + d.abs() as f32 * w.triple_same_finger_per_semitone;
        }
    } else {
        let (lo, hi, s) = if fa < fc { (fa, fc, d) } else { (fc, fa, -d) };
        let [min_prac, min_comf, _, _, max_comf, max_prac] = span_table(lo, hi);

        // Position-change count: half change = 1, full change = 2
        if s < min_comf || s > max_comf {
            let between = (a.x < b.x && b.x < c.x) || (a.x > b.x && b.x > c.x);
            let full = fb == 1 && between && (s < min_prac || s > max_prac);
            cost += if full {
                w.position_change_full
            } else {
                w.position_change_half
            };
        }
        // Position-change size
        if s < min_comf {
            cost += (min_comf - s) as f32 * w.position_change_size;
        } else if s > max_comf {
            cost += (s - max_comf) as f32 * w.position_change_size;
        }
    }

    // 3, 4 and 5 in a row, in any order
    let mut group = [fa, fb, fc];
    group.sort_unstable();
    if group == [3, 4, 5] {
        cost += w.three_four_five;
    }

    // Thumb / little finger on a black key followed by a white key
    if b.black && !c.black && (fb == 1 || fb == 5) {
        cost += w.black_then_white;
    }

    cost
}

/// Small tie-breaker preferring spans that match a relaxed five-finger position.
fn natural_deviation(lo: u8, hi: u8, s: i32, w: &Weights) -> f32 {
    let natural = FINGER_OFFSET[hi as usize - 1] - FINGER_OFFSET[lo as usize - 1];
    (s as f32 - natural).abs() * w.natural
}

fn chord_cost(fingers: &[u8], keys: &[Key], w: &Weights) -> f32 {
    let mut cost: f32 = if keys.len() == 1 {
        key_cost(fingers[0], keys[0], w)
    } else {
        // In a chord the hand sits over the black keys anyway, so the thumb on a
        // black key is far less awkward than in a melodic line.
        fingers
            .iter()
            .zip(keys)
            .filter(|(f, k)| **f == 1 && k.black)
            .count() as f32
            * w.chord_thumb_on_black
    };
    for i in 1..fingers.len() {
        let s = keys[i].x - keys[i - 1].x;
        cost += span_cost(fingers[i - 1], fingers[i], s, w) * w.chord_span;
        cost += natural_deviation(fingers[i - 1], fingers[i], s, w);
    }
    cost
}

fn anchor(fingers: &[u8], keys: &[Key]) -> f32 {
    let sum: f32 = fingers
        .iter()
        .zip(keys)
        .map(|(f, k)| k.x as f32 - FINGER_OFFSET[*f as usize - 1])
        .sum();
    sum / fingers.len() as f32
}

fn transition_cost(a: &Event, fa: &[u8], b: &Event, fb: &[u8], w: &Weights) -> f32 {
    let timing = Timing::between(a, b);
    if timing.is_rest(w) {
        // The hand lifts during a rest: spans and crossings don't apply, only a
        // slight preference for not moving the hand far.
        return (anchor(fa, &a.keys) - anchor(fb, &b.keys)).abs() * w.drift * w.rest;
    }
    if a.keys.len() == 1 && b.keys.len() == 1 {
        // Position thinking: prefer keeping the hand in one five-finger position.
        let drift = (anchor(fa, &a.keys) - anchor(fb, &b.keys)).abs();
        move_cost(fa[0], a.keys[0], fb[0], b.keys[0], timing, w) + drift * w.drift
    } else {
        // Chords: penalise moving the whole hand, and sliding a finger to another note.
        let mut cost = (anchor(fa, &a.keys) - anchor(fb, &b.keys)).abs() * w.chord_drift;
        for (f, key) in fb.iter().zip(&b.keys) {
            if let Some(i) = fa.iter().position(|x| x == f)
                && a.keys[i].x != key.x
            {
                cost += w.chord_slide;
            }
        }
        cost
    }
}

/// Second-order cost over three consecutive events. Only single notes played
/// without a long rest in between are linked this way.
#[allow(clippy::too_many_arguments)]
fn second_order_cost(
    a: &Event,
    fa: &[u8],
    b: &Event,
    fb: &[u8],
    c: &Event,
    fc: &[u8],
    w: &Weights,
) -> f32 {
    if a.keys.len() != 1 || b.keys.len() != 1 || c.keys.len() != 1 {
        return 0.0;
    }
    if Timing::between(a, b).is_rest(w) || Timing::between(b, c).is_rest(w) {
        return 0.0;
    }
    triple_cost(fa[0], a.keys[0], fb[0], b.keys[0], fc[0], c.keys[0], w)
}

/// All strictly increasing finger tuples of length `k`.
fn finger_combinations(k: usize) -> Vec<Vec<u8>> {
    fn go(start: u8, k: usize, cur: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
        if cur.len() == k {
            out.push(cur.clone());
            return;
        }
        for f in start..=5 {
            cur.push(f);
            go(f + 1, k, cur, out);
            cur.pop();
        }
    }
    let mut out = Vec::new();
    go(1, k, &mut Vec::with_capacity(k), &mut out);
    out
}

/// Pick the cheapest fingering for a run of events (each with 1..=5 keys).
///
/// Second-order Viterbi: the state is the fingering of the previous and the current
/// event, so costs can look at three consecutive events.
fn solve(events: &[Event], w: &Weights) -> Vec<Vec<u8>> {
    let n = events.len();
    if n == 0 {
        return Vec::new();
    }

    let states: Vec<Vec<Vec<u8>>> = events
        .iter()
        .map(|e| finger_combinations(e.keys.len()))
        .collect();
    let local: Vec<Vec<f32>> = states
        .iter()
        .zip(events)
        .map(|(st, e)| st.iter().map(|s| chord_cost(s, &e.keys, w)).collect())
        .collect();

    if n == 1 {
        let best = (0..states[0].len())
            .min_by(|a, b| local[0][*a].total_cmp(&local[0][*b]))
            .unwrap();
        return vec![states[0][best].clone()];
    }

    // cost[p * len(i) + c]: best cost of events 0..=i ending with states (p, c)
    // for events (i - 1, i). back[i][p * len(i) + c]: best state of event i - 2.
    let width = |i: usize| states[i].len();
    let mut cost: Vec<f32> = Vec::with_capacity(width(0) * width(1));
    for p in 0..width(0) {
        for c in 0..width(1) {
            cost.push(
                local[0][p]
                    + local[1][c]
                    + transition_cost(&events[0], &states[0][p], &events[1], &states[1][c], w),
            );
        }
    }
    let mut back: Vec<Vec<usize>> = vec![Vec::new(), Vec::new()];

    for i in 2..n {
        let mut next_cost = Vec::with_capacity(width(i - 1) * width(i));
        let mut next_back = Vec::with_capacity(width(i - 1) * width(i));
        for p in 0..width(i - 1) {
            for c in 0..width(i) {
                let trans = transition_cost(
                    &events[i - 1],
                    &states[i - 1][p],
                    &events[i],
                    &states[i][c],
                    w,
                );
                let (best_pp, best) = (0..width(i - 2))
                    .map(|pp| {
                        let triple = second_order_cost(
                            &events[i - 2],
                            &states[i - 2][pp],
                            &events[i - 1],
                            &states[i - 1][p],
                            &events[i],
                            &states[i][c],
                            w,
                        );
                        (pp, cost[pp * width(i - 1) + p] + triple)
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap();
                next_cost.push(best + trans + local[i][c]);
                next_back.push(best_pp);
            }
        }
        cost = next_cost;
        back.push(next_back);
    }

    let best = (0..cost.len())
        .min_by(|a, b| cost[*a].total_cmp(&cost[*b]))
        .unwrap();
    let mut p = best / width(n - 1);
    let mut c = best % width(n - 1);
    let mut result = vec![Vec::new(); n];
    for i in (1..n).rev() {
        result[i] = states[i][c].clone();
        if i >= 2 {
            let pp = back[i][p * width(i) + c];
            c = p;
            p = pp;
        } else {
            result[0] = states[0][p].clone();
        }
    }
    result
}

/// A note played by one hand, as input to [`finger_hand`].
#[derive(Debug, Clone, Copy)]
pub struct HandNote {
    /// Seconds
    pub start: f32,
    /// Seconds
    pub end: f32,
    pub pitch: u8,
}

fn build_events(notes: &[HandNote], hand: Hand) -> Vec<Event> {
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by(|a, b| notes[*a].start.total_cmp(&notes[*b].start));

    let chord_window = CHORD_WINDOW.as_secs_f32();
    let mut events: Vec<Event> = Vec::new();
    let mut i = 0;
    while i < order.len() {
        let group_start = notes[order[i]].start;
        let mut j = i;
        while j < order.len() && notes[order[j]].start - group_start <= chord_window {
            j += 1;
        }

        let group = &order[i..j];
        let mut pitches: Vec<u8> = group.iter().map(|n| notes[*n].pitch).collect();
        pitches.sort_unstable();
        pitches.dedup();
        if hand == Hand::Left {
            pitches.reverse();
        }

        let keys = pitches
            .iter()
            .map(|p| Key {
                x: if hand == Hand::Right {
                    *p as i32
                } else {
                    -(*p as i32)
                },
                black: is_black(*p),
            })
            .collect();
        let members = pitches
            .iter()
            .map(|p| {
                group
                    .iter()
                    .filter(|n| notes[**n].pitch == *p)
                    .copied()
                    .collect()
            })
            .collect();
        let end = group
            .iter()
            .map(|n| notes[*n].end)
            .fold(group_start, f32::max);

        events.push(Event {
            start: group_start,
            end,
            keys,
            members,
        });
        i = j;
    }
    events
}

/// Suggest a finger (1 = thumb .. 5 = little finger) for each note played by one hand.
/// Notes that can't be fingered (more than five keys at once) get `None`.
pub fn finger_hand(notes: &[HandNote], hand: Hand) -> Vec<Option<u8>> {
    finger_hand_with(notes, hand, &Weights::DEFAULT)
}

/// [`finger_hand`] with custom cost weights, for tuning.
pub fn finger_hand_with(notes: &[HandNote], hand: Hand, weights: &Weights) -> Vec<Option<u8>> {
    let mut fingers = vec![None; notes.len()];
    let events = build_events(notes, hand);

    // Chords with more than five distinct keys in one hand can't be fingered;
    // leave them unlabelled and solve the runs between them independently.
    for run in events.split(|e| e.keys.len() > 5) {
        for (event, event_fingers) in run.iter().zip(solve(run, weights)) {
            for (members, finger) in event.members.iter().zip(event_fingers) {
                for &n in members {
                    fingers[n] = Some(finger);
                }
            }
        }
    }
    fingers
}

/// Fill in `MidiNote::finger` for every non-drum note in `tracks`.
pub fn assign_fingering(tracks: &mut [MidiTrack]) {
    let is_piano_note = |n: &crate::MidiNote| n.channel != DRUM_CHANNEL;

    let note_tracks: Vec<usize> = tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.notes.iter().any(is_piano_note))
        .map(|(i, _)| i)
        .collect();

    let mut left = Vec::new();
    let mut right = Vec::new();
    if note_tracks.len() == 2 {
        // One track per hand: the higher one is the right hand
        let mean = |i: usize| {
            let notes: Vec<_> = tracks[i]
                .notes
                .iter()
                .filter(|n| is_piano_note(n))
                .collect();
            notes.iter().map(|n| n.note as f32).sum::<f32>() / notes.len() as f32
        };
        let (a, b) = (note_tracks[0], note_tracks[1]);
        let right_track = if mean(a) >= mean(b) { a } else { b };
        for &t in &note_tracks {
            for (n, note) in tracks[t].notes.iter().enumerate() {
                if is_piano_note(note) {
                    if t == right_track {
                        right.push((t, n));
                    } else {
                        left.push((t, n));
                    }
                }
            }
        }
    } else {
        // Otherwise split all notes between the hands
        let refs: Vec<(usize, usize)> = note_tracks
            .iter()
            .flat_map(|&t| {
                tracks[t]
                    .notes
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| is_piano_note(note))
                    .map(move |(n, _)| (t, n))
            })
            .collect();
        let notes: Vec<HandNote> = refs
            .iter()
            .map(|&(t, n)| {
                let note = &tracks[t].notes[n];
                HandNote {
                    start: note.start.as_secs_f32(),
                    end: note.end.as_secs_f32(),
                    pitch: note.note,
                }
            })
            .collect();
        for (r, hand) in refs.into_iter().zip(hands::split_hands(&notes)) {
            match hand {
                Hand::Left => left.push(r),
                Hand::Right => right.push(r),
            }
        }
    }

    let mut fingers: Vec<Vec<Option<u8>>> =
        tracks.iter().map(|t| vec![None; t.notes.len()]).collect();

    for (hand, refs) in [(Hand::Left, &left), (Hand::Right, &right)] {
        let notes: Vec<HandNote> = refs
            .iter()
            .map(|&(t, n)| {
                let note = &tracks[t].notes[n];
                HandNote {
                    start: note.start.as_secs_f32(),
                    end: note.end.as_secs_f32(),
                    pitch: note.note,
                }
            })
            .collect();
        for (&(t, n), finger) in refs.iter().zip(finger_hand(&notes, hand)) {
            fingers[t][n] = finger;
        }
    }

    for (track, fingers) in tracks.iter_mut().zip(fingers) {
        let notes: Vec<_> = track
            .notes
            .iter()
            .zip(fingers)
            .map(|(note, finger)| crate::MidiNote {
                finger,
                ..note.clone()
            })
            .collect();
        track.notes = Arc::from(notes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn melody(pitches: &[u8], hand: Hand) -> Vec<u8> {
        let notes: Vec<_> = pitches
            .iter()
            .enumerate()
            .map(|(i, p)| HandNote {
                start: i as f32 * 0.25,
                end: (i + 1) as f32 * 0.25,
                pitch: *p,
            })
            .collect();
        finger_hand(&notes, hand)
            .into_iter()
            .map(|f| f.unwrap())
            .collect()
    }

    fn chord(pitches: &[u8], hand: Hand) -> Vec<u8> {
        let notes: Vec<_> = pitches
            .iter()
            .map(|p| HandNote {
                start: 0.0,
                end: 1.0,
                pitch: *p,
            })
            .collect();
        finger_hand(&notes, hand)
            .into_iter()
            .map(|f| f.unwrap())
            .collect()
    }

    const C_MAJOR_UP: [u8; 8] = [60, 62, 64, 65, 67, 69, 71, 72];

    #[test]
    fn right_hand_c_major_scale() {
        assert_eq!(melody(&C_MAJOR_UP, Hand::Right), [1, 2, 3, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn left_hand_c_major_scale_descending() {
        let mut down = C_MAJOR_UP.map(|p| p - 12);
        down.reverse();
        assert_eq!(melody(&down, Hand::Left), [1, 2, 3, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn right_hand_c_major_scale_descending() {
        let mut down = C_MAJOR_UP;
        down.reverse();
        assert_eq!(melody(&down, Hand::Right), [5, 4, 3, 2, 1, 3, 2, 1]);
    }

    #[test]
    fn left_hand_c_major_scale_ascending() {
        let up = C_MAJOR_UP.map(|p| p - 12);
        assert_eq!(melody(&up, Hand::Left), [5, 4, 3, 2, 1, 3, 2, 1]);
    }

    /// From the left hand of Imagine Dragons' Radioactive: E3 stays under the
    /// hand instead of going 1-4-1 to keep the thumb off G#3.
    #[test]
    fn left_hand_thumb_on_black_key_in_chord() {
        let note = |start: f32, end: f32, pitch: u8| HandNote { start, end, pitch };
        let notes = [
            note(0.0, 1.0, 40),
            note(0.0, 1.0, 47),
            note(0.0, 1.0, 52),
            note(1.0, 1.5, 52),
            note(1.0, 1.5, 56),
            note(1.5, 1.75, 52),
            note(1.75, 2.0, 47),
        ];
        let fingers: Vec<u8> = finger_hand(&notes, Hand::Left)
            .into_iter()
            .map(|f| f.unwrap())
            .collect();
        // E2-B2-E3 with 5-2-1, then E3-G#3 with 2-1 (was 4-2)
        assert_eq!(fingers[..5], [5, 2, 1, 2, 1]);
    }

    #[test]
    fn five_finger_position() {
        assert_eq!(
            melody(&[60, 62, 64, 65, 67, 65, 64, 62, 60], Hand::Right),
            [1, 2, 3, 4, 5, 4, 3, 2, 1]
        );
    }

    #[test]
    fn triad() {
        assert_eq!(chord(&[60, 64, 67], Hand::Right), [1, 3, 5]);
        assert_eq!(chord(&[48, 52, 55], Hand::Left), [5, 3, 1]);
    }

    fn timed(pitches: &[u8], step: f32, length: f32, hand: Hand) -> Vec<u8> {
        let notes: Vec<_> = pitches
            .iter()
            .enumerate()
            .map(|(i, p)| HandNote {
                start: i as f32 * step,
                end: i as f32 * step + length,
                pitch: *p,
            })
            .collect();
        finger_hand(&notes, hand)
            .into_iter()
            .map(|f| f.unwrap())
            .collect()
    }

    #[test]
    fn fast_repeated_notes_change_fingers() {
        let f = timed(&[64; 6], 0.1, 0.09, Hand::Right);
        assert!(f.windows(2).all(|w| w[0] != w[1]), "{f:?}");
    }

    #[test]
    fn slow_repeated_notes_keep_finger() {
        let f = timed(&[64; 4], 0.6, 0.5, Hand::Right);
        assert!(f.windows(2).all(|w| w[0] == w[1]), "{f:?}");
    }

    #[test]
    fn rest_lets_hand_reposition() {
        // C D E, a long rest, then the same C D E an octave higher: both groups
        // should get the same fingering instead of stretching to keep one position.
        let notes: Vec<_> = [
            (60, 0.0),
            (62, 0.3),
            (64, 0.6),
            (72, 2.0),
            (74, 2.3),
            (76, 2.6),
        ]
        .iter()
        .map(|&(pitch, start)| HandNote {
            start,
            end: start + 0.3,
            pitch,
        })
        .collect();
        let f: Vec<_> = finger_hand(&notes, Hand::Right)
            .into_iter()
            .map(|f| f.unwrap())
            .collect();
        assert_eq!(f[..3], f[3..], "{f:?}");
    }

    #[test]
    fn real_file_gets_fingers() {
        let started = std::time::Instant::now();
        let midi = crate::MidiFile::new("../test.mid").unwrap();
        eprintln!("load + fingering: {:?}", started.elapsed());
        let notes: Vec<_> = midi
            .tracks
            .iter()
            .flat_map(|t| t.notes.iter())
            .filter(|n| n.channel != DRUM_CHANNEL)
            .collect();
        assert!(!notes.is_empty());
        let labelled = notes.iter().filter(|n| n.finger.is_some()).count();
        assert!(
            labelled * 10 >= notes.len() * 9,
            "{labelled}/{}",
            notes.len()
        );
        assert!(
            notes
                .iter()
                .all(|n| n.finger.is_none_or(|f| (1..=5).contains(&f)))
        );
    }
}

#[cfg(test)]
mod debug {
    use super::*;

    /// Itemised cost of a given fingering of a melody, for tuning.
    pub fn explain(pitches: &[u8], fingers: &[u8], hand: Hand, step: f32) -> f32 {
        let notes: Vec<_> = pitches
            .iter()
            .enumerate()
            .map(|(i, p)| HandNote {
                start: i as f32 * step,
                end: (i + 1) as f32 * step,
                pitch: *p,
            })
            .collect();
        let events = build_events(&notes, hand);
        let f: Vec<Vec<u8>> = fingers.iter().map(|f| vec![*f]).collect();
        let mut total = 0.0;
        let mut line = String::new();
        for i in 0..events.len() {
            let w = &Weights::DEFAULT;
            let local = chord_cost(&f[i], &events[i].keys, w);
            let trans = if i >= 1 {
                transition_cost(&events[i - 1], &f[i - 1], &events[i], &f[i], w)
            } else {
                0.0
            };
            let triple = if i >= 2 {
                second_order_cost(
                    &events[i - 2],
                    &f[i - 2],
                    &events[i - 1],
                    &f[i - 1],
                    &events[i],
                    &f[i],
                    w,
                )
            } else {
                0.0
            };
            total += local + trans + triple;
            line += &format!("{}:{:.0}+{:.0}+{:.0} ", fingers[i], local, trans, triple);
        }
        eprintln!("{total:7.1}  {line}");
        total
    }

    #[test]
    #[ignore]
    fn explain_scales() {
        let lh_c: Vec<u8> = vec![36, 38, 40, 41, 43, 45, 47, 48, 50, 52, 53, 55, 57, 59, 60];
        explain(
            &lh_c,
            &[5, 4, 3, 2, 1, 3, 2, 1, 4, 3, 2, 1, 3, 2, 1],
            Hand::Left,
            0.2,
        );
        explain(
            &lh_c,
            &[3, 2, 1, 4, 3, 2, 1, 4, 3, 2, 1, 4, 3, 2, 1],
            Hand::Left,
            0.2,
        );
        let rh_bb: Vec<u8> = vec![58, 60, 62, 63, 65, 67, 69, 70, 72, 74, 75, 77, 79, 81, 82];
        explain(
            &rh_bb,
            &[2, 1, 2, 3, 1, 2, 3, 4, 1, 2, 3, 1, 2, 3, 4],
            Hand::Right,
            0.2,
        );
        explain(
            &rh_bb,
            &[1, 2, 1, 2, 3, 4, 1, 2, 3, 4, 1, 2, 3, 4, 5],
            Hand::Right,
            0.2,
        );
    }
}

#[cfg(test)]
mod motif_stats {
    //! Why there's no "keep repeated motifs consistent" rule: on the Clementi set the
    //! algorithm already reuses a motif's fingering more often than the editor does
    //! (about 84% vs 76% for 5-note motifs), and adding a consistency cost lowered
    //! the match rate at every weight and motif length tried.

    use super::*;
    use std::collections::HashMap;

    const MOTIF_LEN: usize = 5;

    /// How consistently repeated motifs are fingered, by the editor and by us:
    /// share of (occurrence, position) pairs that match the first occurrence.
    #[test]
    #[ignore]
    fn motif_consistency() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fingering-data/clementi-op42"
        );
        let (mut ed_same, mut ed_total, mut our_same, mut our_total) = (0, 0, 0, 0);
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "txt") {
                continue;
            }
            let notes = pig::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for hand in [Hand::Right, Hand::Left] {
                let part: Vec<_> = notes.iter().filter(|n| n.hand == hand).collect();
                let input: Vec<HandNote> = part.iter().map(|n| n.note).collect();
                let events = build_events(&input, hand);
                if events.len() < MOTIF_LEN * 2 {
                    continue;
                }
                let ours = solve(&events, &Weights::DEFAULT);
                let editor: Vec<Option<u8>> = events
                    .iter()
                    .map(|e| part[e.members[0][0]].finger.filter(|_| e.keys.len() == 1))
                    .collect();

                let mut groups: HashMap<Vec<(i32, bool)>, Vec<usize>> = HashMap::new();
                for start in 0..=events.len() - MOTIF_LEN {
                    let w = &events[start..start + MOTIF_LEN];
                    if w.iter().any(|e| e.keys.len() != 1) {
                        continue;
                    }
                    let shape = w
                        .iter()
                        .map(|e| (e.keys[0].x - w[0].keys[0].x, e.keys[0].black))
                        .collect();
                    let s = groups.entry(shape).or_default();
                    if s.last().is_none_or(|l| start >= l + MOTIF_LEN) {
                        s.push(start);
                    }
                }
                for starts in groups.values().filter(|s| s.len() >= 2) {
                    let first = starts[0];
                    for &start in &starts[1..] {
                        for k in 0..MOTIF_LEN {
                            if let (Some(a), Some(b)) = (editor[first + k], editor[start + k]) {
                                ed_total += 1;
                                ed_same += usize::from(a == b);
                            }
                            our_total += 1;
                            our_same += usize::from(ours[first + k][0] == ours[start + k][0]);
                        }
                    }
                }
            }
        }
        eprintln!(
            "editor consistency {:.1}% ({ed_same}/{ed_total}), ours {:.1}% ({our_same}/{our_total})",
            ed_same as f32 * 100.0 / ed_total as f32,
            our_same as f32 * 100.0 / our_total as f32
        );
    }
}
