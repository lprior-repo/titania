use std::path::Path;

use titania_core::{LaneFailure, TargetProject};

use super::{CARGO_DYLINT_TOOL, DYLINT_RULE_IDS, lane_error_failure, library_path_text};
use crate::{
    CommandIn, CommandOutput,
    dylint_lane::{DylintLibrarySource, DylintLoad, PINNED_NIGHTLY},
};

fn failure(reason: &str) -> LaneFailure {
    LaneFailure::Infra { tool: String::from(CARGO_DYLINT_TOOL), reason: String::from(reason) }
}

fn pinned_path(load: &DylintLoad) -> Option<&Path> {
    match load {
        DylintLoad::LibraryPath { source: DylintLibrarySource::PinnedNightly, path } => Some(path),
        DylintLoad::LibraryPath { .. } | DylintLoad::Metadata => None,
    }
}

pub(super) fn verify(target: &TargetProject, load: &DylintLoad) -> Result<(), LaneFailure> {
    let Some(path) = pinned_path(load) else { return Ok(()) };
    let library = library_path_text(path)?;
    let output = CommandIn::new(target, "rustup")
        .and_then(|mut command| {
            command
                .inherit_env()
                .env("CARGO_TERM_COLOR", "never")
                .args(&[
                    "run",
                    PINNED_NIGHTLY,
                    "cargo",
                    "dylint",
                    "list",
                    "--no-metadata",
                    "--lib-path",
                ])
                .arg(library)
                .run_capture_raw()
        })
        .map_err(|error| lane_error_failure(&error))?;
    if !output.success() {
        let stderr = output.stderr_str().map_err(|error| lane_error_failure(&error))?;
        return Err(failure(&format!("cannot list pinned Titania rules: {stderr}")));
    }
    validate(output.stdout_str().map_err(|error| lane_error_failure(&error))?)
}

fn validate(listing: &str) -> Result<(), LaneFailure> {
    let mut lines = listing.lines().map(str::trim).filter(|line| !line.is_empty());
    if lines.next() != Some("titania_dylint") {
        return Err(failure("missing pinned Titania plugin identity"));
    }
    let mut seen = [false; DYLINT_RULE_IDS.len()];
    for line in lines.take(DYLINT_RULE_IDS.len().saturating_add(1)) {
        register(line, &mut seen)?;
    }
    if let Some((name, _)) = DYLINT_RULE_IDS.iter().zip(seen).find(|(_, present)| !present) {
        return Err(failure(&format!("missing Titania rule: {name}")));
    }
    Ok(())
}

fn register(line: &str, seen: &mut [bool]) -> Result<(), LaneFailure> {
    let mut fields = line.split_ascii_whitespace();
    let (Some(name), Some("forbid")) = (fields.next(), fields.next()) else {
        return Err(failure(&format!("expected a forbid-level Titania rule: {line}")));
    };
    let slot = DYLINT_RULE_IDS
        .iter()
        .zip(seen)
        .find(|(id, _)| id.eq_ignore_ascii_case(name))
        .ok_or_else(|| failure(&format!("unrecognized Titania rule: {name}")))?;
    if std::mem::replace(slot.1, true) {
        return Err(failure(&format!("duplicate Titania rule: {name}")));
    }
    Ok(())
}

pub(super) fn execution(load: &DylintLoad, output: &CommandOutput) -> Result<(), LaneFailure> {
    let Some(path) = pinned_path(load) else { return Ok(()) };
    let (_, toolchain) = path
        .file_stem()
        .and_then(|name| name.to_str())
        .and_then(|name| name.split_once('@'))
        .ok_or_else(|| failure("missing compiler tag"))?;
    let expected = format!("Checking with toolchain `{toolchain}`");
    let stderr = output.stderr_str().map_err(|error| lane_error_failure(&error))?;
    let mut lines = stderr.lines().map(str::trim);
    if !lines.any(|line| line == expected) || !lines.any(|line| line.starts_with("Finished `")) {
        return Err(failure("no completed Cargo check for the pinned Dylint toolchain"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fmt::Write, path::PathBuf};

    use super::{DYLINT_RULE_IDS, DylintLibrarySource, DylintLoad, execution, validate};
    use crate::command::mock_output;

    fn listing(skip: Option<&str>) -> String {
        let mut text = String::from("titania_dylint\n");
        for name in DYLINT_RULE_IDS.iter().rev().filter(|id| Some(**id) != skip) {
            writeln!(text, "  {} forbid {name}: example", name.to_ascii_lowercase())
                .expect("format registry");
        }
        text
    }

    #[test]
    fn every_rule_is_mandatory_and_non_downgradable() {
        let complete = listing(None);
        assert!(validate(&complete).is_ok());
        for name in DYLINT_RULE_IDS {
            let missing = listing(Some(name));
            assert!(validate(&missing).is_err(), "missing {name}");
            assert!(validate(&format!("{complete}{name} forbid\n")).is_err(), "duplicate {name}");
            for level in ["allow", "warn", "deny", ""] {
                assert!(validate(&format!("{missing}{name} {level}\n")).is_err(), "{level} {name}");
            }
        }
    }

    #[test]
    fn empty_foreign_and_unknown_registries_cannot_prove_cleanliness() {
        let complete = listing(None);
        for listing in [
            String::new(),
            complete.replace("titania_dylint", "other"),
            format!("{complete}unrecognized forbid\n"),
        ] {
            assert!(validate(&listing).is_err());
        }
    }

    #[test]
    fn successful_exit_needs_both_the_pinned_driver_and_a_completed_build_in_order() {
        let load = DylintLoad::LibraryPath {
            source: DylintLibrarySource::PinnedNightly,
            path: PathBuf::from("libtitania_dylint@nightly-pinned.so"),
        };
        let start = "Checking with toolchain `nightly-pinned`";
        let end = "Finished `dev` profile";
        for (log, valid) in [
            (String::new(), false),
            (String::from(start), false),
            (String::from(end), false),
            (format!("{end}\n{start}"), false),
            (format!("Checking with toolchain `other`\n{end}"), false),
            (format!("{start}\n    {end}"), true),
        ] {
            let output = mock_output(0, b"", log.as_bytes()).expect("command result");
            assert_eq!(execution(&load, &output).is_ok(), valid, "{log}");
        }
    }
}
