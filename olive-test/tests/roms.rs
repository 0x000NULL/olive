//! The gate: every entry of `tests/golden.toml` (test ROMs) and `tests/compat.toml` (games)
//! must pass, except entries marked `skip` or `known_fail` (COMPAT.md says why).

use olive_test::checks::Base;
use olive_test::compat::{self, Status};
use olive_test::golden::GoldenFile;

fn run(manifest: &str, base: Base, env: &str) {
    if base.dir().is_none() {
        if base == Base::Tests && olive_test::tests_required() {
            panic!("{env} is not set and OLIVE_TESTS_REQUIRED=1");
        }
        eprintln!("skipped: {env} not set (run scripts/fetch-tests.ps1)");
        return;
    }
    let g = GoldenFile::load(&olive_test::repo_root().join(manifest)).expect("manifest parses");
    let results = compat::run_manifest(&g, base, None);
    for r in &results {
        eprintln!("{:<10} {}  {}", r.status.word(), r.entry.path, r.detail);
    }
    if base == Base::Tests && olive_test::tests_required() {
        let missing: Vec<_> = results.iter().filter(|r| r.status == Status::Missing).map(|r| r.entry.path.clone()).collect();
        assert!(missing.is_empty(), "test ROMs missing: {missing:?}");
    }
    let failed: Vec<_> = compat::failures(&results).iter().map(|r| format!("{}: {}", r.entry.path, r.detail)).collect();
    assert!(failed.is_empty(), "{} failing:\n{}", failed.len(), failed.join("\n"));
}

#[test]
fn golden_roms() {
    run("tests/golden.toml", Base::Tests, "OLIVE_TESTS_DIR");
}

#[test]
fn compat_roms() {
    run("tests/compat.toml", Base::Roms, "OLIVE_ROMS");
}
