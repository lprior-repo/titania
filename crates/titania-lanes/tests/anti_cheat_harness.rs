use titania_lanes::run_lane::harness::{HarnessError, completed_runs, verify_programs};

const SUMMARY_TWO_PASSED: &str = "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";

#[test]
fn an_exit_zero_before_later_tests_leaves_the_run_unfinished() {
    let stdout = "running 3 tests\ntest first ... ok\n";
    assert_eq!(completed_runs(stdout), Err(HarnessError::Unfinished { announced: 3 }));
}

#[test]
fn a_silent_harness_false_program_is_reported_as_a_missing_program() {
    let stderr = "     Running tests/silent.rs (target/debug/deps/silent-1)\n";
    assert_eq!(
        verify_programs("", stderr),
        Err(HarnessError::MissingPrograms { programs: 1, runs: 0 })
    );
}

#[test]
fn honest_two_test_run_passes_with_both_names_listed() {
    let stdout = format!("running 2 tests\ntest a ... ok\ntest b ... ok\n\n{SUMMARY_TWO_PASSED}");
    let stderr = "     Running unittests src/lib.rs (target/debug/deps/t-1)\n";
    let summary = verify_programs(&stdout, stderr).expect("honest run is accepted");
    assert_eq!(summary.passed().iter().map(String::as_str).collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!(summary.tests(), 2);
}
