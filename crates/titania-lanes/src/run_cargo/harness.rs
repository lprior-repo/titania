use std::collections::BTreeSet;

use thiserror::Error;

const LABELS: [&str; 5] = [" passed", " failed", " ignored", " measured", " filtered out"];

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HarnessSummary {
    passed: BTreeSet<String>,
    ignored: BTreeSet<String>,
    runs: u64,
    tests: u64,
}

impl HarnessSummary {
    #[must_use]
    pub const fn passed(&self) -> &BTreeSet<String> {
        &self.passed
    }

    #[must_use]
    pub const fn ignored(&self) -> &BTreeSet<String> {
        &self.ignored
    }

    #[must_use]
    pub const fn runs(&self) -> u64 {
        self.runs
    }

    #[must_use]
    pub const fn tests(&self) -> u64 {
        self.tests
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HarnessError {
    #[error("{announced} tests were announced but the run never printed its result line")]
    Unfinished { announced: u64 },
    #[error("a run of {announced} tests began before the previous run printed its result line")]
    Interleaved { announced: u64 },
    #[error("a result line appeared with no run announced before it")]
    Unannounced,
    #[error("{counted} outcomes were reported for {announced} announced tests")]
    CountMismatch { announced: u64, counted: u64 },
    #[error("{failed} tests failed")]
    Failures { failed: u64 },
    #[error("test {name} failed")]
    TestFailed { name: String },
    #[error("a run ended with a result that is not ok: {line}")]
    NotOk { line: String },
    #[error("{filtered} tests were filtered out and did not run")]
    Filtered { filtered: u64 },
    #[error("a count is not a valid number: {text} ({reason})")]
    InvalidCount { text: String, reason: String },
    #[error("the outcome counts overflow")]
    Overflow,
    #[error("a result line is malformed: {line}")]
    Malformed { line: String },
    #[error("{programs} test programs ran but only {runs} completed a run")]
    MissingPrograms { programs: u64, runs: u64 },
}

#[derive(Debug, PartialEq, Eq)]
struct Counts {
    passed: u64,
    failed: u64,
    ignored: u64,
    measured: u64,
    filtered: u64,
}

enum Line<'a> {
    Start(&'a str),
    Result,
    Test(&'a str, &'a str),
    Other,
}

pub fn completed_runs(stdout: &str) -> Result<HarnessSummary, HarnessError> {
    let mut summary = HarnessSummary::default();
    let mut open: Option<u64> = None;
    for line in stdout.lines().map(str::trim) {
        open = advance(open, line, &mut summary)?;
    }
    open.map_or(Ok(summary), |announced| Err(HarnessError::Unfinished { announced }))
}

pub fn verify_programs(stdout: &str, stderr: &str) -> Result<HarnessSummary, HarnessError> {
    let summary = completed_runs(stdout)?;
    let programs = program_count(stderr);
    if summary.runs() < programs {
        return Err(HarnessError::MissingPrograms { programs, runs: summary.runs() });
    }
    Ok(summary)
}

#[must_use]
pub fn program_count(stderr: &str) -> u64 {
    stderr
        .lines()
        .filter(|line| is_program_line(line.trim()))
        .fold(0, |count, _| count.saturating_add(1))
}

fn is_program_line(trimmed: &str) -> bool {
    trimmed.strip_prefix("Running ").is_some_and(|rest| rest.ends_with(')'))
        || trimmed.starts_with("Doc-tests ")
}

fn advance(
    open: Option<u64>,
    line: &str,
    summary: &mut HarnessSummary,
) -> Result<Option<u64>, HarnessError> {
    match classify(line) {
        Line::Start(text) => start(open, parse_number(text)?),
        Line::Result => finish(open, line, summary),
        Line::Test(name, status) => record(open.is_some(), name, status, summary).map(|()| open),
        Line::Other => Ok(open),
    }
}

fn classify(line: &str) -> Line<'_> {
    if line.starts_with("test result: ") {
        Line::Result
    } else if let Some(text) = announced_text(line) {
        Line::Start(text)
    } else {
        test_parts(line).map_or(Line::Other, |(name, status)| Line::Test(name, status))
    }
}

fn announced_text(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("running ")?;
    rest.strip_suffix(" tests").or_else(|| rest.strip_suffix(" test"))
}

fn test_parts(line: &str) -> Option<(&str, &str)> {
    line.strip_prefix("test ")?.split_once(" ... ")
}

const fn start(open: Option<u64>, announced: u64) -> Result<Option<u64>, HarnessError> {
    match open {
        Some(_) => Err(HarnessError::Interleaved { announced }),
        None => Ok(Some(announced)),
    }
}

fn finish(
    open: Option<u64>,
    line: &str,
    summary: &mut HarnessSummary,
) -> Result<Option<u64>, HarnessError> {
    let announced = open.ok_or(HarnessError::Unannounced)?;
    parse_result(line)?.check(announced)?;
    summary.runs = summary.runs.saturating_add(1);
    summary.tests = summary.tests.saturating_add(announced);
    Ok(None)
}

fn record(
    in_run: bool,
    name: &str,
    status: &str,
    summary: &mut HarnessSummary,
) -> Result<(), HarnessError> {
    if !in_run {
        return Ok(());
    }
    if status.starts_with("FAILED") {
        return Err(HarnessError::TestFailed { name: name.to_owned() });
    }
    if status == "ok" {
        summary.passed.extend([name.to_owned()]);
    } else if status == "ignored" || status.starts_with("ignored, ") {
        summary.ignored.extend([name.to_owned()]);
    }
    Ok(())
}

fn parse_result(line: &str) -> Result<Counts, HarnessError> {
    let body = line.strip_prefix("test result: ").ok_or_else(|| malformed(line))?;
    let fields =
        body.strip_prefix("ok. ").ok_or_else(|| HarnessError::NotOk { line: line.to_owned() })?;
    parse_counts(line, fields)
}

fn parse_counts(line: &str, fields: &str) -> Result<Counts, HarnessError> {
    let slots = fields
        .trim_end_matches(';')
        .split("; ")
        .filter(|field| !field.starts_with("finished in "))
        .try_fold([None; 5], |slots, field| place(line, slots, field))?;
    complete(line, slots)
}

fn place(
    line: &str,
    slots: [Option<u64>; 5],
    field: &str,
) -> Result<[Option<u64>; 5], HarnessError> {
    let (index, value) = count_field(line, field)?;
    let mut next = slots;
    let slot = next.get_mut(index).ok_or_else(|| malformed(line))?;
    if slot.is_some() {
        return Err(malformed(line));
    }
    *slot = Some(value);
    Ok(next)
}

fn count_field(line: &str, field: &str) -> Result<(usize, u64), HarnessError> {
    let (index, digits) = LABELS
        .iter()
        .enumerate()
        .find_map(|(index, label)| field.strip_suffix(label).map(|digits| (index, digits)))
        .ok_or_else(|| malformed(line))?;
    Ok((index, parse_number(digits)?))
}

fn complete(line: &str, slots: [Option<u64>; 5]) -> Result<Counts, HarnessError> {
    let [passed, failed, ignored, measured, filtered] = slots;
    Ok(Counts {
        passed: passed.ok_or_else(|| malformed(line))?,
        failed: failed.ok_or_else(|| malformed(line))?,
        ignored: ignored.ok_or_else(|| malformed(line))?,
        measured: measured.ok_or_else(|| malformed(line))?,
        filtered: filtered.ok_or_else(|| malformed(line))?,
    })
}

impl Counts {
    fn check(&self, announced: u64) -> Result<(), HarnessError> {
        let counted = [self.passed, self.failed, self.ignored, self.measured]
            .into_iter()
            .try_fold(0_u64, u64::checked_add)
            .ok_or(HarnessError::Overflow)?;
        match (self.failed, self.filtered, counted == announced) {
            (failed, _, _) if failed > 0 => Err(HarnessError::Failures { failed }),
            (_, filtered, _) if filtered > 0 => Err(HarnessError::Filtered { filtered }),
            (_, _, true) => Ok(()),
            (_, _, false) => Err(HarnessError::CountMismatch { announced, counted }),
        }
    }
}

fn parse_number(text: &str) -> Result<u64, HarnessError> {
    text.parse::<u64>().map_err(|error| HarnessError::InvalidCount {
        text: text.to_owned(),
        reason: error.to_string(),
    })
}

fn malformed(line: &str) -> HarnessError {
    HarnessError::Malformed { line: line.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::{HarnessError, HarnessSummary, completed_runs, program_count, verify_programs};

    const SUMMARY_OK_2: &str = "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";

    fn two_ok() -> String {
        format!("running 2 tests\ntest a ... ok\ntest b ... ok\n\n{SUMMARY_OK_2}")
    }

    fn names(items: &[&str]) -> std::collections::BTreeSet<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn honest_single_run_lists_passed_names_in_sorted_order() {
        let summary = completed_runs(&two_ok()).expect("honest run parses");
        assert_eq!(summary.passed(), &names(&["a", "b"]));
        assert_eq!(summary.ignored(), &names(&[]));
        assert_eq!(summary.runs(), 1);
        assert_eq!(summary.tests(), 2);
    }

    #[test]
    fn honest_output_with_no_runs_parses_to_an_empty_summary() {
        assert_eq!(completed_runs(""), Ok(HarnessSummary::default()));
    }

    #[test]
    fn honest_singular_and_zero_size_runs_are_accepted() {
        let one = "running 1 test\ntest only ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        let zero = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        let summary = completed_runs(&format!("{one}{zero}")).expect("singular and zero parse");
        assert_eq!(summary.passed(), &names(&["only"]));
        assert_eq!(summary.runs(), 2);
        assert_eq!(summary.tests(), 1);
    }

    #[test]
    fn honest_multiple_runs_sum_their_tests() {
        let summary = completed_runs(&format!("{}{}", two_ok(), two_ok())).expect("two runs parse");
        assert_eq!(summary.runs(), 2);
        assert_eq!(summary.tests(), 4);
    }

    #[test]
    fn honest_doc_tests_and_should_panic_names_are_recorded() {
        let stdout = "running 2 tests\ntest src/lib.rs - add (line 3) ... ok\ntest slow - should panic ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
        let summary = completed_runs(stdout).expect("doc and panic names parse");
        assert_eq!(summary.passed(), &names(&["slow - should panic", "src/lib.rs - add (line 3)"]));
    }

    #[test]
    fn honest_ignored_tests_are_listed_and_counted() {
        let stdout = "running 2 tests\ntest a ... ok\ntest b ... ignored, needs network\n\ntest result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        let summary = completed_runs(stdout).expect("ignored run parses");
        assert_eq!(summary.ignored(), &names(&["b"]));
        assert_eq!(summary.passed(), &names(&["a"]));
    }

    #[test]
    fn honest_output_printed_inside_a_run_is_tolerated() {
        let stdout = "running 2 tests\nhello from a test\ntest a ... \nprinted text\ntest b ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        let summary = completed_runs(stdout).expect("interleaved prints parse");
        assert_eq!(summary.passed(), &names(&["b"]));
        assert_eq!(summary.tests(), 2);
    }

    #[test]
    fn honest_crlf_line_endings_parse() {
        let crlf = two_ok().replace('\n', "\r\n");
        assert_eq!(completed_runs(&crlf).map(|s| s.runs()), Ok(1));
    }

    #[test]
    fn run_that_stops_before_its_result_line_is_unfinished() {
        let stdout = "running 3 tests\ntest a ... ok\n";
        assert_eq!(completed_runs(stdout), Err(HarnessError::Unfinished { announced: 3 }));
    }

    #[test]
    fn exit_zero_in_the_middle_leaves_a_later_run_unfinished() {
        let stdout = format!("{}running 2 tests\ntest exits ... ok\n", two_ok());
        assert_eq!(completed_runs(&stdout), Err(HarnessError::Unfinished { announced: 2 }));
    }

    #[test]
    fn a_new_run_before_the_previous_result_is_rejected() {
        let stdout = "running 2 tests\ntest a ... ok\nrunning 1 test\ntest b ... ok\n";
        assert_eq!(completed_runs(stdout), Err(HarnessError::Interleaved { announced: 1 }));
    }

    #[test]
    fn a_forged_run_printed_inside_a_real_run_is_rejected() {
        let forged = "running 1 test\ntest forged ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        let stdout = format!("running 2 tests\ntest a ... ok\n{forged}test b ... ok\n");
        assert_eq!(completed_runs(&stdout), Err(HarnessError::Interleaved { announced: 1 }));
    }

    #[test]
    fn a_result_line_without_any_announced_run_is_rejected() {
        assert_eq!(completed_runs(SUMMARY_OK_2), Err(HarnessError::Unannounced));
    }

    #[test]
    fn a_run_with_fewer_outcomes_than_announced_is_rejected() {
        let stdout = "running 2 tests\ntest a ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        assert_eq!(
            completed_runs(stdout),
            Err(HarnessError::CountMismatch { announced: 2, counted: 1 })
        );
    }

    #[test]
    fn missing_name_lines_are_tolerated_while_counts_stay_strict() {
        let stdout = format!("running 2 tests\ntest a ... ok\n{SUMMARY_OK_2}");
        let summary = completed_runs(&stdout).expect("names are lenient, counts agree");
        assert_eq!(summary.passed(), &names(&["a"]));
        assert_eq!(summary.tests(), 2);
    }

    #[test]
    fn a_failed_test_line_is_rejected_by_name() {
        let stdout = "running 2 tests\ntest a ... ok\ntest b ... FAILED\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        assert_eq!(completed_runs(stdout), Err(HarnessError::TestFailed { name: "b".to_owned() }));
    }

    #[test]
    fn a_failed_result_line_is_rejected_as_not_ok() {
        let line = "test result: FAILED. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s";
        let stdout = format!("running 1 test\ntest a ... ok\n{line}\n");
        assert_eq!(completed_runs(&stdout), Err(HarnessError::NotOk { line: line.to_owned() }));
    }

    #[test]
    fn a_nonzero_failed_count_is_rejected_even_with_an_ok_label() {
        let stdout = "running 2 tests\ntest a ... ok\ntest b ... ok\n\ntest result: ok. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        assert_eq!(completed_runs(stdout), Err(HarnessError::Failures { failed: 1 }));
    }

    #[test]
    fn filtered_out_tests_are_rejected_because_they_did_not_run() {
        let stdout = "running 1 test\ntest a ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n";
        assert_eq!(completed_runs(stdout), Err(HarnessError::Filtered { filtered: 3 }));
    }

    #[test]
    fn non_numeric_counts_are_rejected_with_the_bad_text() {
        let stdout = "running 2 tests\ntest a ... ok\n\ntest result: ok. 1 passed; -1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        assert_eq!(
            completed_runs(stdout),
            Err(HarnessError::InvalidCount {
                text: "-1".to_owned(),
                reason: "invalid digit found in string".to_owned()
            })
        );
        assert_eq!(
            completed_runs("running many tests\n"),
            Err(HarnessError::InvalidCount {
                text: "many".to_owned(),
                reason: "invalid digit found in string".to_owned()
            })
        );
    }

    #[test]
    fn duplicated_and_missing_count_fields_are_malformed() {
        let duplicated = "running 1 test\ntest a ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        assert_eq!(
            completed_runs(duplicated),
            Err(HarnessError::Malformed {
                line: "test result: ok. 1 passed; 0 failed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s".to_owned()
            })
        );
        let missing = "running 1 test\ntest a ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 filtered out;\n";
        assert_eq!(
            completed_runs(missing),
            Err(HarnessError::Malformed {
                line: "test result: ok. 1 passed; 0 failed; 0 ignored; 0 filtered out;".to_owned()
            })
        );
    }

    #[test]
    fn unknown_trailing_fields_are_malformed() {
        let stdout = "running 1 test\ntest a ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; bogus\n";
        assert_eq!(
            completed_runs(stdout),
            Err(HarnessError::Malformed {
                line: "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; bogus".to_owned()
            })
        );
    }

    #[test]
    fn honest_stderr_program_lines_are_counted() {
        let stderr = "   Compiling titania-lanes v0.1.0\n     Running unittests src/lib.rs (target/debug/deps/titania_lanes-abc)\n     Running tests/x.rs (target/debug/deps/x-hash)\n   Doc-tests titania_lanes\n     Finished test profile\n";
        assert_eq!(program_count(stderr), 3);
    }

    #[test]
    fn a_test_printing_a_run_like_line_to_stderr_without_a_path_is_not_a_program() {
        assert_eq!(program_count("Running migrations now\n"), 0);
    }

    #[test]
    fn one_program_per_completed_run_is_accepted() {
        let stderr = "     Running unittests src/lib.rs (target/debug/deps/a-1)\n     Running tests/b.rs (target/debug/deps/b-2)\n";
        assert_eq!(
            verify_programs(&format!("{}{}", two_ok(), two_ok()), stderr).map(|s| s.runs()),
            Ok(2)
        );
    }

    #[test]
    fn a_program_that_never_reported_is_rejected_by_count() {
        let stderr = "     Running unittests src/lib.rs (target/debug/deps/a-1)\n     Running tests/b.rs (target/debug/deps/b-2)\n";
        assert_eq!(
            verify_programs(&two_ok(), stderr),
            Err(HarnessError::MissingPrograms { programs: 2, runs: 1 })
        );
    }

    #[test]
    fn a_harness_false_program_that_prints_nothing_is_rejected() {
        let stderr = "     Running tests/silent.rs (target/debug/deps/silent-9)\n";
        assert_eq!(
            verify_programs("", stderr),
            Err(HarnessError::MissingPrograms { programs: 1, runs: 0 })
        );
    }

    #[test]
    fn a_doc_test_program_without_a_run_is_rejected() {
        let stderr = "   Doc-tests titania_lanes\n";
        assert_eq!(
            verify_programs("", stderr),
            Err(HarnessError::MissingPrograms { programs: 1, runs: 0 })
        );
    }

    #[test]
    fn no_test_targets_at_all_is_clean() {
        assert_eq!(verify_programs("", ""), Ok(HarnessSummary::default()));
    }
}
