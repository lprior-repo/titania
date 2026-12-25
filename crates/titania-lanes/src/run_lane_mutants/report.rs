use std::path::{Path, PathBuf};

use titania_core::{
    MutantOutcomeEntry, MutantRecord, MutantsOutcomes, MutantsRecords, OutcomeSummary,
};

use super::{
    constants::{MAX_ARTIFACT_BYTES, MUTANTS_OUTPUT_DIR},
    error::MutantsLaneError,
    state::MutantsReport,
};
use crate::pipe_capture::{PipeDrainError, read_bounded_utf8};

pub(super) fn read_workspace_report(
    workspace_root: &Path,
    exit_code: i32,
) -> Result<MutantsReport, MutantsLaneError> {
    let output_dir = workspace_root.join(MUTANTS_OUTPUT_DIR);
    let artifact_dir = find_mutants_artifact_dir(&output_dir)?;
    let outcomes_path = artifact_dir.join("outcomes.json");
    let mutants_path = artifact_dir.join("mutants.json");
    let outcomes_label = outcomes_path.display().to_string();
    let mutants_label = mutants_path.display().to_string();
    let outcomes_contents =
        read_capped(&outcomes_path).map_err(|error| MutantsLaneError::OutcomesParse {
            path: Box::from(outcomes_label.as_str()),
            reason: read_failure(&error),
        })?;
    let mutants_contents =
        read_capped(&mutants_path).map_err(|error| MutantsLaneError::MutantsParse {
            path: Box::from(mutants_label.as_str()),
            reason: read_failure(&error),
        })?;
    let outcomes = parse_outcomes(&outcomes_contents, &outcomes_label)?;
    let records = parse_mutants_records(&mutants_contents, &mutants_label)?;
    validate_coverage(&outcomes, &records)?;
    let survivor_names = survivor_names(&outcomes, &outcomes_label)?;
    Ok(MutantsReport { survivor_names, exit_code })
}

pub(super) fn read_capped(path: &Path) -> Result<String, PipeDrainError> {
    std::fs::File::open(path)
        .map_err(PipeDrainError::Io)
        .and_then(|file| read_bounded_utf8(file, MAX_ARTIFACT_BYTES))
}

pub(super) fn read_failure(error: &PipeDrainError) -> Box<str> {
    Box::from(format!("read failed: {error}"))
}

fn validate_coverage(
    outcomes: &MutantsOutcomes,
    records: &[MutantRecord],
) -> Result<(), MutantsLaneError> {
    let unresolved = outcomes.unresolved_count();
    if unresolved > 0 {
        return Err(MutantsLaneError::Unresolved(unresolved));
    }
    if outcomes.tested_count() == 0 {
        return Err(MutantsLaneError::NothingTested { generated: records.len() });
    }
    let covered = sorted_names(
        outcomes.outcomes.iter().filter_map(MutantOutcomeEntry::mutant).map(|mutant| &mutant.name),
    );
    let listed = sorted_names(records.iter().map(|record| &record.name));
    if covered != listed {
        return Err(MutantsLaneError::CoverageMismatch {
            outcomes: covered.len(),
            records: listed.len(),
        });
    }
    Ok(())
}

fn sorted_names<'a>(names: impl Iterator<Item = &'a String>) -> Vec<&'a String> {
    let mut sorted: Vec<&String> = names.collect();
    sorted.sort_unstable();
    sorted
}

pub(super) fn find_mutants_artifact_dir(output_dir: &Path) -> Result<PathBuf, MutantsLaneError> {
    let direct_outcomes = output_dir.join("outcomes.json");
    if direct_outcomes.is_file() {
        return Ok(output_dir.to_owned());
    }
    let nested_dir = output_dir.join(MUTANTS_OUTPUT_DIR);
    if nested_dir.join("outcomes.json").is_file() {
        return Ok(nested_dir);
    }
    Err(MutantsLaneError::ArtifactDir(format!(
        "neither {} nor {} contain an outcomes.json",
        direct_outcomes.display(),
        nested_dir.join("outcomes.json").display()
    )))
}

fn parse_outcomes(outcomes_json: &str, label: &str) -> Result<MutantsOutcomes, MutantsLaneError> {
    MutantsOutcomes::parse_str(outcomes_json, label).map_err(|error| {
        MutantsLaneError::OutcomesParse {
            path: Box::from(label),
            reason: Box::from(error.to_string().as_str()),
        }
    })
}

#[cfg(test)]
fn parse_survivor_names(outcomes_json: &str, label: &str) -> Result<Vec<String>, MutantsLaneError> {
    survivor_names(&parse_outcomes(outcomes_json, label)?, label)
}

fn survivor_names(
    outcomes: &MutantsOutcomes,
    label: &str,
) -> Result<Vec<String>, MutantsLaneError> {
    let names = outcomes
        .outcomes
        .iter()
        .filter(|entry| matches!(entry.summary, OutcomeSummary::MissedMutant))
        .map(|entry| survivor_name_from_entry(entry).ok_or(MutantsLaneError::MissingSurvivorName))
        .collect::<Result<Vec<_>, _>>()?;
    validate_reported_missed_count(outcomes, names.len(), label)?;
    Ok(names)
}

fn survivor_name_from_entry(entry: &MutantOutcomeEntry) -> Option<String> {
    entry.mutant().map(|mutant| mutant.name.clone())
}

fn validate_reported_missed_count(
    outcomes: &MutantsOutcomes,
    actual: usize,
    label: &str,
) -> Result<(), MutantsLaneError> {
    let reported = outcomes.missed.ok_or_else(|| {
        MutantsLaneError::MissedCountMismatch(format!("{label} has no missed count"))
    })?;
    let reported = usize::try_from(reported).map_err(|error| {
        MutantsLaneError::MissedCountMismatch(format!(
            "reported missed-mutant count exceeds platform limits: {error}"
        ))
    })?;
    if reported != actual {
        return Err(MutantsLaneError::MissedCountMismatch(format!(
            "{label} reports {reported} missed mutants but carries {actual}"
        )));
    }
    Ok(())
}

pub(super) fn parse_mutants_records(
    mutants_json: &str,
    label: &str,
) -> Result<Vec<MutantRecord>, MutantsLaneError> {
    let records = MutantsRecords::parse_str(mutants_json, label).map_err(|error| {
        MutantsLaneError::MutantsParse {
            path: Box::from(label),
            reason: Box::from(error.to_string().as_str()),
        }
    })?;
    Ok(records.into_inner())
}

pub(super) fn validate_report_exit(report: &MutantsReport) -> Result<(), MutantsLaneError> {
    if report.exit_code == 0 {
        return Ok(());
    }
    if report.exit_code == 2 && !report.survivor_names.is_empty() {
        return Ok(());
    }
    Err(MutantsLaneError::CargoMutantsExit(report.exit_code))
}

#[cfg(test)]
mod tests {
    use titania_core::{MutantOutcomeEntry, MutantScenarioData, OutcomeScenario, OutcomeSummary};

    use super::{
        MutantsReport, parse_survivor_names, survivor_name_from_entry, validate_report_exit,
        validate_reported_missed_count,
    };

    fn entry_with_scenario(name: &str, summary: OutcomeSummary) -> MutantOutcomeEntry {
        MutantOutcomeEntry {
            scenario: OutcomeScenario::Mutant {
                mutant: MutantScenarioData {
                    name: name.to_owned(),
                    package: String::from("titania-core"),
                    file: String::from("src/lib.rs"),
                    span: None,
                    genre: None,
                    replacement: None,
                },
            },
            summary,
            log_path: None,
            diff_path: None,
        }
    }

    fn payload_with_missed(missed: Option<u64>) -> String {
        let payload = serde_json::json!({
            "outcomes": [{
                "scenario": {"Mutant": {
                    "name": "src/lib.rs:1:5: replace foo",
                    "package": "titania-core",
                    "file": "src/lib.rs"
                }},
                "summary": "MissedMutant"
            }],
            "missed": missed
        });
        serde_json::to_string(&payload)
            .unwrap_or_else(|error| panic!("payload must serialise: {error}"))
    }

    #[test]
    fn survivor_name_picks_mutant_name_under_scenario_object() {
        let entry =
            entry_with_scenario("src/lib.rs:1:5: replace foo", OutcomeSummary::MissedMutant);
        let name = survivor_name_from_entry(&entry);
        assert_eq!(name.as_deref(), Some("src/lib.rs:1:5: replace foo"));
    }

    #[test]
    fn survivor_name_returns_none_for_baseline_payload() {
        let entry = MutantOutcomeEntry {
            scenario: OutcomeScenario::Baseline(String::from("Baseline")),
            summary: OutcomeSummary::Success,
            log_path: None,
            diff_path: None,
        };
        assert_eq!(survivor_name_from_entry(&entry), None);
    }

    #[test]
    fn parse_survivor_names_returns_empty_for_clean_run() {
        let payload = serde_json::json!({
            "outcomes": [{
                "scenario": {"Mutant": {
                    "name": "src/lib.rs:1:5: replace foo",
                    "package": "titania-core",
                    "file": "src/lib.rs"
                }},
                "summary": "Success"
            }],
            "missed": 0
        });
        let payload_text = serde_json::to_string(&payload)
            .unwrap_or_else(|error| panic!("payload must serialise: {error}"));
        let names = parse_survivor_names(&payload_text, "fake/outcomes.json")
            .unwrap_or_else(|error| panic!("parse must succeed: {error}"));
        assert!(names.is_empty(), "clean run produces no survivors");
    }

    #[test]
    fn validate_reported_missed_count_accepts_matching_aggregate() {
        let outcomes = titania_core::MutantsOutcomes::parse_str(
            &payload_with_missed(Some(1)),
            "fake/outcomes.json",
        )
        .unwrap_or_else(|error| panic!("parse must succeed: {error}"));
        validate_reported_missed_count(&outcomes, 1, "fake/outcomes.json")
            .unwrap_or_else(|error| panic!("matching aggregate must validate: {error}"));
    }

    #[test]
    fn validate_reported_missed_count_rejects_mismatch() {
        let outcomes = titania_core::MutantsOutcomes::parse_str(
            &payload_with_missed(Some(2)),
            "fake/outcomes.json",
        )
        .unwrap_or_else(|error| panic!("parse must succeed: {error}"));
        let result = validate_reported_missed_count(&outcomes, 1, "fake/outcomes.json");
        assert!(result.is_err(), "aggregate mismatch must surface typed error");
    }

    #[test]
    fn report_exit_two_is_accepted_only_with_survivors() {
        let with_survivors = MutantsReport {
            survivor_names: vec![String::from("src/lib.rs:1:5: replace foo")],
            exit_code: 2,
        };
        assert!(validate_report_exit(&with_survivors).is_ok());
        let without_survivors = MutantsReport { survivor_names: Vec::new(), exit_code: 2 };
        assert!(validate_report_exit(&without_survivors).is_err());
        let timeout_with_survivors = MutantsReport {
            survivor_names: vec![String::from("src/lib.rs:1:5: replace foo")],
            exit_code: 3,
        };
        assert!(validate_report_exit(&timeout_with_survivors).is_err());
    }

    fn report_for(
        summaries: &[&str],
        listed: usize,
    ) -> Result<MutantsReport, super::MutantsLaneError> {
        let name = |index: usize| format!("src/lib.rs:{index}:5: replace foo");
        let mutant = |index: usize| {
            serde_json::json!({
                "name": name(index), "package": "titania-core", "file": "src/lib.rs"
            })
        };
        let baseline = serde_json::json!({"scenario": "Baseline", "summary": "Success"});
        let outcomes = std::iter::once(baseline)
            .chain(summaries.iter().enumerate().map(|(index, summary)| {
                serde_json::json!({"scenario": {"Mutant": mutant(index)}, "summary": summary})
            }))
            .collect::<Vec<_>>();
        let missed = summaries.iter().filter(|summary| **summary == "MissedMutant").count();
        let records = (0..listed).map(mutant).collect::<Vec<_>>();
        let workspace = tempfile::tempdir().expect("tempdir");
        let output = workspace.path().join("mutants.out/mutants.out");
        std::fs::create_dir_all(&output).expect("output dir");
        let outcomes = serde_json::json!({"outcomes": outcomes, "missed": missed}).to_string();
        std::fs::write(output.join("outcomes.json"), outcomes).expect("outcomes");
        let records = serde_json::Value::from(records).to_string();
        std::fs::write(output.join("mutants.json"), records).expect("records");
        super::read_workspace_report(workspace.path(), 0)
    }

    #[test]
    fn an_honest_run_with_some_unviable_mutants_is_read() {
        let clean = report_for(&["CaughtMutant", "Unviable"], 2).expect("clean run");
        assert!(clean.survivor_names.is_empty());
        let missed = report_for(&["CaughtMutant", "MissedMutant"], 2).expect("missed run");
        assert_eq!(missed.survivor_names, ["src/lib.rs:1:5: replace foo"]);
    }

    #[test]
    fn a_run_that_tested_no_mutant_is_an_error() {
        for summaries in [&[][..], &["Unviable", "Unviable"], &["Success"]] {
            let result = report_for(summaries, summaries.len());
            assert!(
                matches!(result, Err(super::MutantsLaneError::NothingTested { generated }) if generated == summaries.len()),
                "{summaries:?}: {result:?}"
            );
        }
    }

    #[test]
    fn a_timeout_failure_or_unknown_outcome_is_an_error() {
        for summary in ["Timeout", "Failure"] {
            let result = report_for(&["CaughtMutant", summary], 2);
            assert!(matches!(result, Err(super::MutantsLaneError::Unresolved(1))), "{result:?}");
        }
        let unknown = report_for(&["CaughtMutant", "missedMutant"], 2);
        assert!(
            matches!(unknown, Err(super::MutantsLaneError::OutcomesParse { .. })),
            "{unknown:?}"
        );
    }

    #[test]
    fn outcomes_must_cover_exactly_the_listed_mutants() {
        for listed in [0, 1, 3] {
            let result = report_for(&["CaughtMutant", "CaughtMutant"], listed);
            assert!(
                matches!(result, Err(super::MutantsLaneError::CoverageMismatch { outcomes: 2, records }) if records == listed),
                "{result:?}"
            );
        }
    }

    #[test]
    fn a_missing_missed_count_is_an_error() {
        let result = parse_survivor_names(&payload_with_missed(None), "fake/outcomes.json");
        assert!(
            matches!(result, Err(super::MutantsLaneError::MissedCountMismatch(_))),
            "{result:?}"
        );
    }

    #[test]
    fn a_missed_outcome_without_a_mutant_is_an_error() {
        let payload =
            r#"{"outcomes": [{"scenario": "Baseline", "summary": "MissedMutant"}], "missed": 0}"#;
        let result = parse_survivor_names(payload, "fake/outcomes.json");
        assert!(matches!(result, Err(super::MutantsLaneError::MissingSurvivorName)), "{result:?}");
    }
}
