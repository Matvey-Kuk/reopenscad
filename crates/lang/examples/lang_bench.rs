//! Timing harness for the front-end: parse time and total evaluation time of one design,
//! averaged over N runs. Kept because evaluation speed is a stated goal (the engraving
//! fixtures take about 25 ms each; 1.9 million expression evaluations at ~11 ns).
//!
//!     cargo run --release -p reopenscad-lang --example lang_bench -- FILE [N]

use reopenscad_lang::parser::ParseSession;
use reopenscad_lang::*;
use std::time::Instant;
fn main() {
    let path = std::env::args().nth(1).unwrap();
    let n: usize = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(20);
    let text = std::fs::read_to_string(&path).unwrap();
    let t = Instant::now();
    for _ in 0..n {
        let mut s = ParseSession::new(&FsLoader);
        s.parse_file(&path, &text).unwrap();
    }
    println!("parse: {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / n as f64);
    let t = Instant::now();
    for _ in 0..n {
        evaluate(&path, &FsLoader, &NoHost, &EvalOptions::default()).unwrap();
    }
    println!("total: {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / n as f64);
}
