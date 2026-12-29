//! Contract of the measurement-only layer. Build with rustc --test on Windows.
#[path = "trace.rs"]
mod spec97;

#[test]
fn tracks_scope_identity_and_timestamps_across_threads() {
    let home = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("spec97-selftest-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let session = spec97::start_at(&home);
    let one = spec97::request();
    let two = spec97::request();
    assert_ne!(one, two);
    let primary = spec97::enter(one);
    assert_eq!(spec97::current(), one);
    {
        let _nested = spec97::enter(two);
        assert_eq!(spec97::current(), two);
    }
    std::thread::spawn(move || {
        assert_eq!(spec97::current(), 0);
        let _id = spec97::enter(one);
        let _read = spec97::span("query.test");
    })
    .join()
    .unwrap();
    assert_eq!(spec97::current(), one);
    drop(primary);
    spec97::next_frame();
    spec97::mark("paint.end");
    spec97::metric("dxgi.id", 1, 77, 0, 0);
    drop(session);
    let result = std::fs::read_to_string(home.join("spec97.tsv")).unwrap();
    assert!(result.contains("query.test\tbegin"));
    assert!(result.contains("query.test\tend"));
    assert!(result.contains("dxgi.id\tpoint\t1\t77"));
    assert!(result.lines().last().unwrap().starts_with("complete\t"));
    for phase in ["begin", "end"] {
        let row = result
            .lines()
            .find(|x| x.contains(&format!("query.test\t{phase}")))
            .unwrap();
        assert_eq!(row.split('\t').nth(2).unwrap(), one.to_string());
    }
}
