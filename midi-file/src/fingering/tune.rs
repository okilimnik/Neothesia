//! Fit the cost-model [`Weights`] to the benchmarks by coordinate descent.
//!
//!     cargo test --release -p midi-file tune_weights -- --ignored --nocapture
//!
//! Fits on the even-numbered Clementi Op. 42 files plus the textbook corpus, and
//! reports the odd-numbered Clementi files as a held-out check. Prints the fitted
//! weights for pasting into `Weights::DEFAULT`.

use super::{Weights, corpus, pig};

/// Share of the objective given to the textbook corpus (the rest is Clementi).
const TEXTBOOK_SHARE: f32 = 0.3;
const MULTIPLIERS: [f32; 6] = [0.0, 0.5, 0.75, 1.33, 2.0, 3.0];
/// Minimum objective gain (percentage points) to accept a change; avoids chasing noise.
const MIN_GAIN: f32 = 0.05;
const MAX_ROUNDS: usize = 4;
/// Left as they are: `slide` is effectively a hard constraint, and the timing weights
/// can't be fitted because the benchmark notes use notated rather than played timing.
const FIXED: &[&str] = &[
    "slide",
    "detached",
    "rest",
    "fast_repeat",
    "detached_slide",
    "detached_slide_per_semitone",
    "rest_gap",
    "detached_gap",
    "detached_ratio",
    "fast_ioi",
];

/// Weights fitted on recorded performances by [`tune_timing_weights`].
const TIMING: &[&str] = &[
    "detached",
    "rest",
    "fast_repeat",
    "detached_slide",
    "detached_slide_per_semitone",
    "rest_gap",
    "detached_gap",
    "detached_ratio",
    "fast_ioi",
];

fn rate((hit, total): (usize, usize)) -> f32 {
    hit as f32 * 100.0 / total.max(1) as f32
}

fn load_clementi() -> (Vec<Vec<pig::PigNote>>, Vec<Vec<pig::PigNote>>) {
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
    let (mut train, mut test) = (Vec::new(), Vec::new());
    for (i, path) in paths.iter().enumerate() {
        let notes = pig::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        if i % 2 == 0 {
            train.push(notes);
        } else {
            test.push(notes);
        }
    }
    (train, test)
}

fn clementi_score(set: &[Vec<pig::PigNote>], w: &Weights) -> (usize, usize) {
    set.iter()
        .map(|notes| pig::score_with(notes, w))
        .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
}

#[test]
#[ignore]
fn tune_weights() {
    let (train, test) = load_clementi();
    let cases = corpus::cases();

    let objective = |w: &Weights| {
        let c = rate(clementi_score(&train, w));
        let t = rate(corpus::score_with(&cases, w));
        (c * (1.0 - TEXTBOOK_SHARE) + t * TEXTBOOK_SHARE, c, t)
    };

    let report = |label: &str, w: &Weights| {
        let (obj, c, t) = objective(w);
        let held_out = rate(clementi_score(&test, w));
        eprintln!(
            "{label:<8} objective {obj:5.2}  clementi-train {c:5.2}  textbook {t:5.2}  \
             clementi-held-out {held_out:5.2}"
        );
    };

    let mut values = Weights::DEFAULT.values();
    let (mut best, ..) = objective(&Weights::DEFAULT);
    report("default", &Weights::DEFAULT);

    for round in 1..=MAX_ROUNDS {
        let mut improved = false;
        for (i, name) in Weights::NAMES.iter().enumerate() {
            if FIXED.contains(name) {
                continue;
            }
            let current = values[i];
            let mut candidates: Vec<f32> = MULTIPLIERS
                .iter()
                .map(|m| (current * m * 100.0).round() / 100.0)
                .collect();
            if current == 0.0 {
                candidates.extend([0.25, 0.5, 1.0, 2.0]);
            }

            let results: Vec<(f32, f32)> = std::thread::scope(|s| {
                let handles: Vec<_> = candidates
                    .iter()
                    .map(|&v| {
                        let mut trial = values.clone();
                        trial[i] = v;
                        let objective = &objective;
                        s.spawn(move || (v, objective(&Weights::from_values(&trial)).0))
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });

            let (v, score) = results
                .into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            if score > best + MIN_GAIN {
                eprintln!("round {round}: {name} {current} -> {v}  ({best:.2} -> {score:.2})");
                values[i] = v;
                best = score;
                improved = true;
            }
        }
        if !improved {
            break;
        }
    }

    let tuned = Weights::from_values(&values);
    report("default", &Weights::DEFAULT);
    report("tuned", &tuned);

    eprintln!("\nFitted weights:");
    for (name, (old, new)) in Weights::NAMES
        .iter()
        .zip(Weights::DEFAULT.values().into_iter().zip(&values))
    {
        let mark = if old != *new {
            "  // was ".to_string() + &old.to_string()
        } else {
            String::new()
        };
        eprintln!("    {name} = {new:?},{mark}");
    }
}

fn load_dir(dir: &str) -> Vec<Vec<pig::PigNote>> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|p| pig::parse(&std::fs::read_to_string(p).unwrap()).unwrap())
        .collect()
}

/// Fit the timing weights on recorded performances: PianoVAM's automatic fingering
/// labels, converted with `tools/pianovam_to_pig.py`. Fits on half the recordings and
/// reports the other half, plus the hand-checked labels, as checks. PianoVAM is CC BY-NC, so it's read from local paths:
///
///     PIANOVAM_AUTO=<dir> PIANOVAM_GT=<dir> \
///       cargo test --release -p midi-file tune_timing_weights -- --ignored --nocapture
#[test]
#[ignore]
fn tune_timing_weights() {
    let all_auto = load_dir(&std::env::var("PIANOVAM_AUTO").expect("set PIANOVAM_AUTO"));
    // Fit on half of the recordings, report the other half as held out
    let auto: Vec<_> = all_auto.iter().step_by(2).cloned().collect();
    let auto_test: Vec<_> = all_auto.iter().skip(1).step_by(2).cloned().collect();
    let gt = load_dir(&std::env::var("PIANOVAM_GT").expect("set PIANOVAM_GT"));
    let (clementi_train, clementi_test) = load_clementi();
    let clementi: Vec<_> = clementi_train.into_iter().chain(clementi_test).collect();
    let cases = corpus::cases();

    let report = |label: &str, w: &Weights| {
        eprintln!(
            "{label:<8} auto-train {:5.2}  auto-held-out {:5.2}  gt {:5.2}  clementi {:5.2}  \
             textbook {:5.2}",
            rate(clementi_score(&auto, w)),
            rate(clementi_score(&auto_test, w)),
            rate(clementi_score(&gt, w)),
            rate(clementi_score(&clementi, w)),
            rate(corpus::score_with(&cases, w)),
        );
    };
    report("default", &Weights::DEFAULT);

    let objective = |values: &[f32]| rate(clementi_score(&auto, &Weights::from_values(values)));
    let mut values = Weights::DEFAULT.values();
    let mut best = objective(&values);
    for round in 1..=MAX_ROUNDS {
        let mut improved = false;
        for (i, name) in Weights::NAMES.iter().enumerate() {
            if !TIMING.contains(name) {
                continue;
            }
            let current = values[i];
            let mut candidates: Vec<f32> = MULTIPLIERS
                .iter()
                .map(|m| (current * m * 1000.0).round() / 1000.0)
                .collect();
            if current == 0.0 {
                candidates.extend([0.25, 0.5, 1.0, 2.0]);
            }
            let results: Vec<(f32, f32)> = std::thread::scope(|s| {
                let handles: Vec<_> = candidates
                    .iter()
                    .map(|&v| {
                        let mut trial = values.clone();
                        trial[i] = v;
                        let objective = &objective;
                        s.spawn(move || (v, objective(&trial)))
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });
            let (v, score) = results
                .into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            if score > best + MIN_GAIN {
                eprintln!("round {round}: {name} {current} -> {v}  ({best:.2} -> {score:.2})");
                values[i] = v;
                best = score;
                improved = true;
            }
        }
        if !improved {
            break;
        }
    }

    let tuned = Weights::from_values(&values);
    report("tuned", &tuned);
    for (name, (old, new)) in Weights::NAMES
        .iter()
        .zip(Weights::DEFAULT.values().into_iter().zip(&values))
    {
        if old != *new {
            eprintln!("    {name} = {new:?},  // was {old}");
        }
    }
}
