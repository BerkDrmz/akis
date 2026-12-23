mod support;

use std::fs::{self, File};

#[test]
fn removes_fixture_when_test_scope_ends() {
    let path = {
        let fixture = support::fixture("cleanup-regression");
        fs::write(fixture.path().join("payload"), b"example").unwrap();
        fixture.path().to_path_buf()
    };
    assert!(!path.exists());
}

#[test]
fn removes_fixture_when_test_panics() {
    let mut path = None;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let fixture = support::fixture("panic-regression");
        path = Some(fixture.path().to_path_buf());
        fs::write(fixture.path().join("payload"), b"example").unwrap();
        panic!("expected test panic");
    }));
    assert!(outcome.is_err());
    assert!(!path.unwrap().exists());
}

#[test]
fn only_reclaims_marked_fixtures_without_a_live_lock() {
    let root = tempfile::tempdir().unwrap();
    let stale = root.path().join("case-abandoned");
    let active = root.path().join("case-active");
    let unmarked = root.path().join("case-unmarked");
    for dir in [&stale, &active, &unmarked] {
        fs::create_dir(dir).unwrap();
    }
    File::create(stale.join(".fixture.lock")).unwrap();
    let lock = File::create(active.join(".fixture.lock")).unwrap();
    lock.lock().unwrap();

    support::reclaim_abandoned(root.path());

    assert!(!stale.exists());
    assert!(active.exists());
    assert!(unmarked.exists());
}
