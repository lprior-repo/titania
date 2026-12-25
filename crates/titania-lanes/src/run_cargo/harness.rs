use std::collections::BTreeSet;

use thiserror::Error;
use toml_edit::{ArrayOfTables, DocumentMut, Item, TableLike};

const LABELS: [&str; 5] = [" passed", " failed", " ignored", " measured", " filtered out"];
const TARGET_KINDS: [&str; 4] = ["test", "bench", "example", "bin"];

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HarnessError {
    #[error(
        "a test program announced {announced} tests but never printed its result line, so something ended it early, such as process::exit inside a test"
    )]
    Unfinished { announced: u64 },
    #[error(
        "a run of {announced} tests was announced inside another run; a test that starts a test program must capture its output with Command::output"
    )]
    Interleaved { announced: u64 },
    #[error("a test outcome was printed outside every announced run: {line}")]
    Unannounced { line: String },
    #[error("test {name} started but never reported its outcome")]
    NoOutcome { name: String },
    #[error(
        "a run announced {announced} tests, its result line counts {counted} and {listed} different tests reported an outcome; the three numbers must agree"
    )]
    CountMismatch { announced: u64, counted: u64, listed: u64 },
    #[error("test {name} failed")]
    TestFailed { name: String },
    #[error("a run ended with a result that is not ok: {line}")]
    NotOk { line: String },
    #[error("{filtered} tests were filtered out and did not run")]
    Filtered { filtered: u64 },
    #[error("a result line is malformed: {line}")]
    Malformed { line: String },
    #[error(
        "cargo started {programs} test programs but only {runs} reported a run; a program ended before its tests began, or its harness is replaced without harness = false in its manifest"
    )]
    MissingRuns { programs: u64, runs: u64 },
    #[error(
        "cargo started {programs} test programs but {runs} runs were reported; something other than the test harness printed a run"
    )]
    ExtraRuns { programs: u64, runs: u64 },
}

#[derive(Debug, Default)]
struct Run {
    announced: u64,
    passed: BTreeSet<String>,
    ignored: BTreeSet<String>,
    waiting: Option<String>,
}

#[derive(Debug, Default)]
struct Transcript {
    open: Option<Run>,
    runs: u64,
    documented: u64,
    stray: Option<String>,
}

#[derive(Debug, Default)]
struct Programs {
    harnessed: u64,
    custom: u64,
    documented: u64,
}

pub fn verify_programs(
    stdout: &str,
    stderr: &str,
    custom_harnesses: &BTreeSet<String>,
) -> Result<(), HarnessError> {
    let transcript = stdout.lines().try_fold(Transcript::default(), read)?;
    let programs = stderr
        .lines()
        .fold(Programs::default(), |programs, line| programs.count(line.trim(), custom_harnesses));
    check_programs(transcript, &programs)
}

#[must_use]
pub fn custom_harness_names(manifest: &str) -> BTreeSet<String> {
    let Ok(document) = manifest.parse::<DocumentMut>() else {
        return BTreeSet::new();
    };
    let targets = TARGET_KINDS
        .iter()
        .filter_map(|kind| document.get(kind))
        .flat_map(tables)
        .filter(|target| has_custom_harness(target))
        .filter_map(|target| program_name(&target));
    let library = document
        .get("lib")
        .and_then(Item::as_table_like)
        .filter(|library| has_custom_harness(*library))
        .and_then(|library| program_name(library).or_else(|| package_name(&document)));
    targets.chain(library).collect()
}

fn tables(item: &Item) -> ArrayOfTables {
    let Ok(found) = item.clone().into_array_of_tables() else {
        return ArrayOfTables::new();
    };
    found
}

fn package_name(document: &DocumentMut) -> Option<String> {
    document.get("package").and_then(Item::as_table_like).and_then(program_name)
}

fn has_custom_harness(target: &dyn TableLike) -> bool {
    target.get("harness").and_then(Item::as_bool) == Some(false)
}

fn program_name(target: &dyn TableLike) -> Option<String> {
    target.get("name").and_then(Item::as_str).map(|name| name.replace('-', "_"))
}

impl Programs {
    fn count(mut self, line: &str, custom_harnesses: &BTreeSet<String>) -> Self {
        let slot = match executable_name(line) {
            Some(name) if custom_harnesses.contains(name) => &mut self.custom,
            Some(_) => &mut self.harnessed,
            None if line.starts_with("Doc-tests ") => &mut self.documented,
            None => return self,
        };
        *slot = slot.saturating_add(1);
        self
    }
}

fn executable_name(line: &str) -> Option<&str> {
    let (_, path) = line.strip_prefix("Running ")?.strip_suffix(')')?.rsplit_once(" (")?;
    let (_, file) = path.rsplit_once(['/', '\\'])?;
    file.rsplit_once('-').map(|(name, _hash)| name)
}

fn read(transcript: Transcript, line: &str) -> Result<Transcript, HarnessError> {
    if line.starts_with("test result: ") {
        return finish(transcript, line);
    }
    if let Some(announced) = announced(line) {
        return start(transcript, announced);
    }
    if let Some((name, status)) = test_parts(line) {
        return record(transcript, line, name, status);
    }
    Ok(Transcript { open: transcript.open.map(|run| settle(run, line)), ..transcript })
}

fn start(transcript: Transcript, announced: u64) -> Result<Transcript, HarnessError> {
    if transcript.open.is_some() {
        return Err(HarnessError::Interleaved { announced });
    }
    Ok(Transcript { open: Some(Run { announced, ..Run::default() }), ..transcript })
}

fn record(
    mut transcript: Transcript,
    line: &str,
    name: &str,
    status: &str,
) -> Result<Transcript, HarnessError> {
    let Some(run) = transcript.open.take() else {
        return Ok(with_stray(transcript, line));
    };
    Ok(Transcript { open: Some(begin(run, name, status)?), ..transcript })
}

fn finish(mut transcript: Transcript, line: &str) -> Result<Transcript, HarnessError> {
    let Some(run) = transcript.open.take() else {
        return Ok(with_stray(transcript, line));
    };
    check_run(&run, line)?;
    let documented = u64::from(is_documentation(&run));
    Ok(Transcript {
        documented: transcript.documented.saturating_add(documented),
        runs: transcript.runs.saturating_add(1),
        ..transcript
    })
}

fn with_stray(transcript: Transcript, line: &str) -> Transcript {
    Transcript { stray: transcript.stray.or_else(|| Some(line.to_owned())), ..transcript }
}

fn check_programs(transcript: Transcript, programs: &Programs) -> Result<(), HarnessError> {
    let Transcript { open, runs, documented, stray } = transcript;
    if let Some(run) = open {
        return Err(HarnessError::Unfinished { announced: run.announced });
    }
    if let Some(line) = stray.filter(|_| programs.custom == 0) {
        return Err(HarnessError::Unannounced { line });
    }
    let required = programs.harnessed.saturating_add(programs.documented);
    let started = required.saturating_add(programs.custom);
    let plain = runs.saturating_sub(documented);
    if runs < required || programs.harnessed > plain {
        return Err(HarnessError::MissingRuns { programs: started, runs });
    }
    if plain > started || (documented > 0 && programs.documented == 0) {
        return Err(HarnessError::ExtraRuns { programs: started, runs });
    }
    Ok(())
}

fn begin(mut run: Run, name: &str, status: &str) -> Result<Run, HarnessError> {
    require_settled(&run)?;
    if status == "FAILED" {
        return Err(HarnessError::TestFailed { name: name.to_owned() });
    }
    if status == "ignored" || status.starts_with("ignored, ") {
        run.ignored.extend([name.to_owned()]);
        return Ok(run);
    }
    run.waiting = Some(name.to_owned());
    Ok(settle(run, status))
}

fn settle(mut run: Run, line: &str) -> Run {
    if line.ends_with("ok") {
        run.passed.extend(run.waiting.take());
    }
    run
}

fn require_settled(run: &Run) -> Result<(), HarnessError> {
    run.waiting.as_ref().map_or(Ok(()), |name| Err(HarnessError::NoOutcome { name: name.clone() }))
}

fn is_documentation(run: &Run) -> bool {
    let mut names = run.passed.iter().chain(&run.ignored).peekable();
    names.peek().is_some() && names.all(|name| name.contains(" (line "))
}

fn check_run(run: &Run, line: &str) -> Result<(), HarnessError> {
    require_settled(run)?;
    let [passed, failed, ignored, measured, filtered] = parse_counts(line)?;
    if failed > 0 {
        return Err(HarnessError::NotOk { line: line.to_owned() });
    }
    if filtered > 0 {
        return Err(HarnessError::Filtered { filtered });
    }
    let counted = passed.saturating_add(ignored).saturating_add(measured);
    let listed = [size(&run.passed), size(&run.ignored)];
    if counted == run.announced && listed == [passed, ignored] {
        return Ok(());
    }
    Err(HarnessError::CountMismatch {
        announced: run.announced,
        counted,
        listed: listed.into_iter().fold(0, u64::saturating_add),
    })
}

fn size(names: &BTreeSet<String>) -> u64 {
    names.iter().fold(0, |count: u64, _| count.saturating_add(1))
}

fn announced(line: &str) -> Option<u64> {
    let rest = line.strip_prefix("running ")?;
    number(rest.strip_suffix(" tests").or_else(|| rest.strip_suffix(" test"))?)
}

fn test_parts(line: &str) -> Option<(&str, &str)> {
    line.strip_prefix("test ")?.split_once(" ... ")
}

fn parse_counts(line: &str) -> Result<[u64; 5], HarnessError> {
    let malformed = || HarnessError::Malformed { line: line.to_owned() };
    let body = line.strip_prefix("test result: ").ok_or_else(malformed)?;
    let body =
        body.strip_prefix("ok. ").ok_or_else(|| HarnessError::NotOk { line: line.to_owned() })?;
    let mut fields = body.split("; ");
    let counts = LABELS.map(|label| fields.next()?.strip_suffix(label).and_then(number));
    let [Some(passed), Some(failed), Some(ignored), Some(measured), Some(filtered)] = counts else {
        return Err(malformed());
    };
    if fields.all(|field| field.starts_with("finished in ")) {
        Ok([passed, failed, ignored, measured, filtered])
    } else {
        Err(malformed())
    }
}

fn number(text: &str) -> Option<u64> {
    let Ok(value) = text.parse::<u64>() else {
        return None;
    };
    Some(value)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{HarnessError, custom_harness_names, verify_programs};

    const ONE_PROGRAM: &str = "     Running unittests src/lib.rs (target/debug/deps/a-1)\n";
    const TWO_PROGRAMS: &str = "     Running unittests src/lib.rs (target/debug/deps/a-1)\n     Running tests/b.rs (target/debug/deps/b_c-2)\n";
    const DOCS: &str = "   Doc-tests a\n";

    fn result_line(passed: usize, ignored: usize) -> String {
        format!(
            "test result: ok. {passed} passed; 0 failed; {ignored} ignored; 0 measured; 0 filtered out; finished in 0.00s"
        )
    }

    fn run_of(names: &[&str]) -> String {
        let count = names.len();
        let lines: String = names.iter().map(|name| format!("test {name} ... ok\n")).collect();
        let noun = if count == 1 { "test" } else { "tests" };
        format!("\nrunning {count} {noun}\n{lines}\n{}\n\n", result_line(count, 0))
    }

    fn verify(stdout: &str, stderr: &str) -> Result<(), HarnessError> {
        verify_programs(stdout, stderr, &BTreeSet::new())
    }

    fn verify_custom(stdout: &str, stderr: &str) -> Result<(), HarnessError> {
        verify_programs(stdout, stderr, &BTreeSet::from(["b_c".to_owned()]))
    }

    fn unannounced(line: &str) -> Result<(), HarnessError> {
        Err(HarnessError::Unannounced { line: line.to_owned() })
    }

    #[test]
    fn honest_runs_of_every_size_are_accepted() {
        assert_eq!(verify("", ""), Ok(()));
        assert_eq!(verify(&run_of(&[]), ONE_PROGRAM), Ok(()));
        assert_eq!(verify(&run_of(&["only"]), ONE_PROGRAM), Ok(()));
        let two = format!("{}{}", run_of(&["a", "b - should panic"]), run_of(&["a"]));
        assert_eq!(verify(&two, TWO_PROGRAMS), Ok(()));
        assert_eq!(verify(&two.replace('\n', "\r\n"), TWO_PROGRAMS), Ok(()));
    }

    #[test]
    fn honest_ignored_tests_are_accepted() {
        let stdout = format!(
            "running 3 tests\ntest a ... ok\ntest b ... ignored, needs network\ntest c ... ignored\n\n{}\n",
            result_line(1, 2)
        );
        assert_eq!(verify(&stdout, ONE_PROGRAM), Ok(()));
    }

    #[test]
    fn honest_child_output_between_a_name_and_its_outcome_is_accepted() {
        let stdout = format!(
            "running 3 tests\ntest a ... hello\nrunning late\nok\ntest b ... abcok\ntest c ... \nok\n\n{}\n",
            result_line(3, 0)
        );
        assert_eq!(verify(&stdout, ONE_PROGRAM), Ok(()));
    }

    #[test]
    fn honest_doc_tests_split_into_two_runs_are_accepted() {
        let merged = run_of(&["src/lib.rs - add (line 1)", "src/lib.rs - add (line 9) - compile"]);
        let standalone = run_of(&["src/lib.rs - add (line 5) - compile fail"]);
        let stdout = format!("{}{merged}{standalone}all doctests ran in 0.1s\n", run_of(&["a"]));
        assert_eq!(verify(&stdout, &format!("{ONE_PROGRAM}{DOCS}")), Ok(()));
    }

    #[test]
    fn a_split_doc_test_run_does_not_hide_a_silent_program() {
        let docs = run_of(&["src/lib.rs - add (line 1)"]);
        let stdout = format!("{}{docs}{docs}", run_of(&["a"]));
        assert_eq!(
            verify(&stdout, &format!("{TWO_PROGRAMS}{DOCS}")),
            Err(HarnessError::MissingRuns { programs: 3, runs: 3 })
        );
    }

    #[test]
    fn a_run_that_stops_before_its_result_line_is_unfinished() {
        let stdout = format!("{}running 2 tests\ntest exits ... ok\n", run_of(&["a"]));
        assert_eq!(verify(&stdout, TWO_PROGRAMS), Err(HarnessError::Unfinished { announced: 2 }));
    }

    #[test]
    fn a_run_printed_inside_another_run_is_rejected() {
        let stdout = format!("running 2 tests\ntest a ... {}", run_of(&["forged"]));
        assert_eq!(verify(&stdout, ONE_PROGRAM), Err(HarnessError::Interleaved { announced: 1 }));
    }

    #[test]
    fn a_forged_result_line_without_every_test_name_is_rejected() {
        let stdout = format!("running 3 tests\ntest a ... ok\n\n{}\n", result_line(3, 0));
        assert_eq!(
            verify(&stdout, ONE_PROGRAM),
            Err(HarnessError::CountMismatch { announced: 3, counted: 3, listed: 1 })
        );
    }

    #[test]
    fn a_forged_result_line_inside_the_first_test_is_rejected() {
        let stdout = format!("running 1 test\ntest a ... \n{}\n", result_line(1, 0));
        assert_eq!(
            verify(&stdout, ONE_PROGRAM),
            Err(HarnessError::NoOutcome { name: "a".to_owned() })
        );
    }

    #[test]
    fn a_repeated_test_name_counts_once() {
        let stdout = run_of(&["a", "a"]);
        assert_eq!(
            verify(&stdout, ONE_PROGRAM),
            Err(HarnessError::CountMismatch { announced: 2, counted: 2, listed: 1 })
        );
    }

    #[test]
    fn a_run_whose_result_counts_fewer_tests_than_announced_is_rejected() {
        let stdout = format!("running 2 tests\ntest a ... ok\n\n{}\n", result_line(1, 0));
        assert_eq!(
            verify(&stdout, ONE_PROGRAM),
            Err(HarnessError::CountMismatch { announced: 2, counted: 1, listed: 1 })
        );
    }

    #[test]
    fn a_passed_test_counted_as_ignored_is_rejected() {
        let stdout = format!("running 1 test\ntest a ... ok\n\n{}\n", result_line(0, 1));
        assert_eq!(
            verify(&stdout, ONE_PROGRAM),
            Err(HarnessError::CountMismatch { announced: 1, counted: 1, listed: 1 })
        );
    }

    #[test]
    fn outcomes_outside_every_run_are_rejected() {
        let line = result_line(2, 0);
        assert_eq!(verify(&line, ONE_PROGRAM), unannounced(&line));
        let trailing = format!("{}test late ... ok\n", run_of(&["a"]));
        assert_eq!(verify(&trailing, ONE_PROGRAM), unannounced("test late ... ok"));
    }

    #[test]
    fn failed_and_filtered_results_are_rejected() {
        let failed = "running 1 test\ntest b ... FAILED\n";
        assert_eq!(
            verify(failed, ONE_PROGRAM),
            Err(HarnessError::TestFailed { name: "b".to_owned() })
        );
        let result =
            |line: &str| verify(&format!("running 1 test\ntest a ... ok\n\n{line}\n"), ONE_PROGRAM);
        let honest = result_line(1, 0);
        [honest.replace("ok.", "FAILED."), honest.replace("0 failed", "1 failed")]
            .into_iter()
            .for_each(|line| assert_eq!(result(&line), Err(HarnessError::NotOk { line })));
        assert_eq!(
            result(&honest.replace("0 filtered", "3 filtered")),
            Err(HarnessError::Filtered { filtered: 3 })
        );
    }

    #[test]
    fn malformed_result_lines_are_rejected() {
        let honest = result_line(1, 0);
        [
            honest.replace("0 failed", "-1 failed"),
            honest.replace("0 failed; ", "0 failed; 0 failed; "),
            honest.replace("0 measured; ", ""),
            honest.replace("finished in", "bogus"),
        ]
        .into_iter()
        .for_each(|line| {
            assert_eq!(
                verify(&format!("running 1 test\ntest a ... ok\n\n{line}\n"), ONE_PROGRAM),
                Err(HarnessError::Malformed { line })
            );
        });
    }

    #[test]
    fn the_number_of_runs_must_match_the_number_of_programs() {
        assert_eq!(
            verify(&run_of(&["a"]), TWO_PROGRAMS),
            Err(HarnessError::MissingRuns { programs: 2, runs: 1 })
        );
        assert_eq!(verify("", DOCS), Err(HarnessError::MissingRuns { programs: 1, runs: 0 }));
        let extra = run_of(&["a"]).repeat(2);
        assert_eq!(
            verify(&extra, ONE_PROGRAM),
            Err(HarnessError::ExtraRuns { programs: 1, runs: 2 })
        );
        let documented = format!("{}{}", run_of(&["a"]), run_of(&["src/lib.rs - a (line 1)"]));
        assert_eq!(
            verify(&documented, ONE_PROGRAM),
            Err(HarnessError::ExtraRuns { programs: 1, runs: 2 })
        );
    }

    #[test]
    fn other_running_lines_on_stderr_are_not_programs() {
        let stderr = format!("Running migrations now\nRunning step (first-1)\n{ONE_PROGRAM}");
        assert_eq!(verify(&run_of(&["a"]), &stderr), Ok(()));
    }

    #[test]
    fn a_silent_program_is_accepted_only_with_harness_false_in_its_manifest() {
        let stdout = format!("{}test result: custom text\n", run_of(&["a"]));
        assert_eq!(verify_custom(&stdout, TWO_PROGRAMS), Ok(()));
        assert_eq!(verify_custom(&run_of(&["a"]).repeat(2), TWO_PROGRAMS), Ok(()));
        assert_eq!(
            verify_custom("", TWO_PROGRAMS),
            Err(HarnessError::MissingRuns { programs: 2, runs: 0 })
        );
    }

    #[test]
    fn harness_false_targets_are_read_from_every_manifest_section() {
        let manifest = "test = [{ name = \"in-line\", harness = false }]\n[package]\nname = \"my-lib\"\n[lib]\nharness = false\n[[bin]]\nname = \"tool\"\nharness = false\n[[bench]]\nname = \"kept\"\nharness = true\n[[example]]\nname = \"plain\"\n";
        assert_eq!(
            custom_harness_names(manifest),
            ["in_line", "my_lib", "tool"].map(str::to_owned).into()
        );
        assert_eq!(custom_harness_names("not toml ="), BTreeSet::new());
    }
}
