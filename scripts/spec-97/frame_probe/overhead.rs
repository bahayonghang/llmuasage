//! Run with rustc -O. Event insertion only, excludes thread contention, renderer and file flush.
#[allow(dead_code)]
#[path = "trace.rs"]
mod spec97;
use std::hint::black_box;

fn measure(label: &str) {
    let mut rounds = [0i64; 20];
    for result in &mut rounds {
        let begin = spec97::tick();
        for _ in 0..1000 {
            spec97::mark(black_box("cost"));
        }
        *result = spec97::tick() - begin;
    }
    println!("{label} {rounds:?}");
}

fn main() {
    let home = std::env::args_os().nth(1).expect("external test directory");
    std::fs::create_dir(&home).unwrap();
    measure("off");
    let session = spec97::start_at(std::path::Path::new(&home));
    measure("on");
    drop(session);
}
