mod git;

use crate::{CliDisposition, EXIT_PASS, EXIT_REJECT};
use std::{fs::File, io::Read as _, path::Path};
use titania_integrity::{
    Change, Violation, existing_tests, manifest, new_tests, protected, scan_change, source, tiger,
};

const LIMIT: usize = 8 * 1024 * 1024;
type Reports = Vec<String>;

pub(super) fn run(args: &[String]) -> CliDisposition {
    let mut reports = Reports::new();
    let result = if args == ["--staged"] {
        git::staged(&mut reports)
    } else {
        args.iter().try_for_each(|path| direct(path, &mut reports))
    };
    match result {
        Err(reason) => CliDisposition::input_error(format!("tiger: {reason}")),
        Ok(()) if reports.is_empty() => CliDisposition::silent(EXIT_PASS),
        Ok(()) => CliDisposition::report(reports.join("\n"), EXIT_REJECT),
    }
}

fn direct(path: &str, reports: &mut Reports) -> Result<(), String> {
    if !source::is_rust(path) || !Path::new(path).is_file() {
        return Err(format!("{path}: expected a regular Rust source file"));
    }
    let mut text = String::new();
    let file = File::open(path).map_err(|err| format!("{path}: {err}"))?;
    let max = u64::try_from(LIMIT).map_err(|err| err.to_string())?;
    let size = file
        .take(max.saturating_add(1))
        .read_to_string(&mut text)
        .map_err(|err| format!("{path}: {err}"))?;
    if size > LIMIT {
        return Err(format!("{path}: input exceeds {LIMIT} bytes"));
    }
    let change = Change { path, before: None, after: Some(&text) };
    rust(&change, reports)?;
    extend(reports, scan_change(&change));
    Ok(())
}

fn rust(change: &Change<'_>, reports: &mut Reports) -> Result<(), String> {
    for (line, rule) in tiger::check(change)? {
        reports.push(format!("{}:{line}: {rule}", change.path));
    }
    Ok(())
}

fn extend(reports: &mut Reports, found: Vec<Violation>) {
    reports.extend(
        found
            .into_iter()
            .filter(|v| !v.rule.is_informational())
            .map(|v| format!("{}:{}: {}: {}", v.path, v.line, v.rule.id(), v.message)),
    );
}

fn staged_change(change: &Change<'_>, reports: &mut Reports) -> Result<(), String> {
    if source::is_rust(change.path) && !source::is_test_path(change.path) {
        rust(change, reports)?;
    }
    if source::is_rust(change.path)
        && source::is_test_path(change.path)
        && let Some(text) = change.after
        && source::parse(text).is_none()
    {
        return Err(format!("{}: invalid test source", change.path));
    }
    extend(reports, scan_change(change));
    extend(reports, manifest::review(change));
    extend(reports, existing_tests::review(change));
    extend(reports, new_tests::review(change));
    Ok(())
}

fn needs_blobs(ids: &Change<'_>, reports: &mut Reports) -> bool {
    let path = ids.path;
    extend(reports, protected::review(ids));
    if matches!(path.rsplit('/').next(), Some("moon.yml" | "moon.yaml")) {
        reports
            .push(format!("{path}:0: INTEGRITY_PROTECTED_FILE: Moon task policy requires review"));
    }
    source::is_rust(path) || Path::new(path).ends_with("Cargo.toml")
}
