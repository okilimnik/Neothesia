//! Evaluate automatic fingering against fingering files in the PIG format, e.g. the
//! PIG dataset (https://beam.kisarazu.ac.jp/research/PianoFingeringDataset/) or the
//! Clementi Op. 42 set in `midi-file/tests/fingering-data/clementi-op42`.
//!
//!     cargo run --release -p midi-file --example fingering_eval -- <directory>
//!
//! Prints the match rate per file and overall (over all fingered notes) and the
//! average per-file rate (PIG's M_gen). On PIG, published methods reach about 64-67%
//! M_gen and pianists agree with each other about 71% of the time.

use midi_file::fingering::pig;
use std::fs;

fn main() {
    let Some(dir) = std::env::args().nth(1) else {
        eprintln!("usage: fingering_eval <directory with *.txt fingering files>");
        std::process::exit(2);
    };

    let mut paths: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .collect();
    paths.sort();

    let (mut total_hit, mut total) = (0, 0);
    let mut rates = Vec::new();
    for path in &paths {
        let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let notes = match pig::parse(&text) {
            Ok(notes) => notes,
            Err(e) => {
                eprintln!("skipping {}: {e}", path.display());
                continue;
            }
        };
        let (hit, scored) = pig::score(&notes);
        if scored == 0 {
            continue;
        }
        let rate = hit as f32 / scored as f32;
        println!(
            "{:<40} {:5.1}%  ({hit}/{scored})",
            path.file_name().unwrap().to_string_lossy(),
            rate * 100.0
        );
        rates.push(rate);
        total_hit += hit;
        total += scored;
    }

    if rates.is_empty() {
        eprintln!("no fingering files found in {dir}");
        std::process::exit(1);
    }
    println!(
        "\noverall {:.1}% ({total_hit}/{total}), per-file average (M_gen) {:.1}% over {} files",
        total_hit as f32 * 100.0 / total as f32,
        rates.iter().sum::<f32>() * 100.0 / rates.len() as f32,
        rates.len()
    );
}
