use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, TableLike};

mod detect;

use crate::{Finding, LaneReport, RuleId, RuleIdError};

pub const RULE_TOKIO_WITHOUT_TURMOIL: &str = "ASYNC_TOKIO_WITHOUT_TURMOIL";
pub const RULE_TURMOIL_SIM_MISSING: &str = "ASYNC_TURMOIL_SIM_MISSING";

const TOKIO: &str = "tokio";
const TURMOIL: &str = "turmoil";
const RUNTIME_TABLES: &[&str] = &["dependencies"];
const SIMULATION_TABLES: &[&str] = &["dev-dependencies", "dependencies"];
const MAX_SCANNED_FILE_BYTES: u64 = 1_048_576;
const INVALID_MANIFEST: &str = "Cargo.toml is not valid TOML";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsyncSimVerdict {
    NoTokio,
    Simulated,
    MissingTurmoil,
    MissingSimulation,
    Unscanned(String),
}

pub fn scan_async_simulation(
    root: &Path,
    manifest_path: &Path,
    report: &mut LaneReport,
) -> Result<AsyncSimVerdict, RuleIdError> {
    let Ok(content) = std::fs::read_to_string(root.join(manifest_path)) else {
        return Ok(AsyncSimVerdict::NoTokio);
    };
    let verdict = match content.parse::<DocumentMut>() {
        Ok(document) => classify(root, manifest_path, &document),
        Err(_parse_error) if content.contains(TOKIO) => {
            AsyncSimVerdict::Unscanned(INVALID_MANIFEST.to_owned())
        }
        Err(_parse_error) => AsyncSimVerdict::NoTokio,
    };
    record_verdict(manifest_path, &content, &verdict, report)?;
    Ok(verdict)
}

fn classify(root: &Path, manifest_path: &Path, document: &DocumentMut) -> AsyncSimVerdict {
    if document.get("package").is_none() || !declares(document, RUNTIME_TABLES, TOKIO) {
        return AsyncSimVerdict::NoTokio;
    }
    if !declares(document, SIMULATION_TABLES, TURMOIL) {
        return AsyncSimVerdict::MissingTurmoil;
    }
    let crate_dir = root.join(manifest_path.parent().map_or_else(PathBuf::new, Path::to_path_buf));
    match crate::collect_rust_sources(&crate_dir) {
        Ok(files) if files.iter().any(|file| runs_turmoil_sim(&crate_dir.join(file))) => {
            AsyncSimVerdict::Simulated
        }
        Ok(_files) => AsyncSimVerdict::MissingSimulation,
        Err(error) => AsyncSimVerdict::Unscanned(error.to_string()),
    }
}

fn record_verdict(
    manifest_path: &Path,
    content: &str,
    verdict: &AsyncSimVerdict,
    report: &mut LaneReport,
) -> Result<(), RuleIdError> {
    if matches!(verdict, AsyncSimVerdict::NoTokio) {
        return Ok(());
    }
    report.record_scan();
    let path = manifest_path.to_string_lossy();
    let line = dependency_line(content, TOKIO);
    let finding = match verdict {
        AsyncSimVerdict::MissingTurmoil => Some(missing_turmoil(&path, line)?),
        AsyncSimVerdict::MissingSimulation => Some(missing_simulation(&path, line, None)?),
        AsyncSimVerdict::Unscanned(reason) => Some(missing_simulation(&path, line, Some(reason))?),
        AsyncSimVerdict::NoTokio | AsyncSimVerdict::Simulated => None,
    };
    match finding {
        Some(finding) => report.push(finding),
        None => report.record_pass(),
    }
    Ok(())
}

fn missing_turmoil(path: &str, line: u32) -> Result<Finding, RuleIdError> {
    Ok(Finding::new(
        RuleId::new(RULE_TOKIO_WITHOUT_TURMOIL)?,
        path,
        line,
        "crate depends on tokio but declares no turmoil dev-dependency; add `turmoil` under [dev-dependencies] and a deterministic simulation test",
    ))
}

fn missing_simulation(path: &str, line: u32, reason: Option<&str>) -> Result<Finding, RuleIdError> {
    let base = "crate depends on tokio but no live #[test] runs a turmoil simulation (turmoil::Builder::new() ... sim.run(), not #[ignore])";
    let message =
        reason.map_or_else(|| base.to_owned(), |why| format!("{base}; sources unscanned: {why}"));
    Ok(Finding::new(RuleId::new(RULE_TURMOIL_SIM_MISSING)?, path, line, message))
}

fn declares(document: &DocumentMut, tables: &[&str], crate_name: &str) -> bool {
    tables.iter().any(|table| {
        table_declares(document.get(table), crate_name)
            || target_tables(document).any(|target| table_declares(target.get(table), crate_name))
    })
}

fn target_tables(document: &DocumentMut) -> impl Iterator<Item = &dyn TableLike> {
    document
        .get("target")
        .and_then(Item::as_table_like)
        .into_iter()
        .flat_map(|targets| targets.iter().filter_map(|(_name, item)| item.as_table_like()))
}

fn table_declares(item: Option<&Item>, crate_name: &str) -> bool {
    item.and_then(Item::as_table_like)
        .is_some_and(|deps| deps.iter().any(|(key, value)| names_crate(key, value, crate_name)))
}

fn names_crate(key: &str, value: &Item, crate_name: &str) -> bool {
    value
        .get("package")
        .and_then(Item::as_str)
        .map_or(key == crate_name, |package| package == crate_name)
}

fn dependency_line(content: &str, crate_name: &str) -> u32 {
    content
        .lines()
        .position(|line| line_declares(line.trim_start(), crate_name))
        .map_or(1, |index| {
            u32::try_from(index).map_or(1, |zero_based| zero_based.saturating_add(1))
        })
}

fn line_declares(line: &str, crate_name: &str) -> bool {
    let quoted = format!("\"{crate_name}\"");
    line.strip_prefix(crate_name).is_some_and(|rest| rest.starts_with([' ', '\t', '=', '.']))
        || (line.contains("package") && line.contains(&quoted))
        || (line.starts_with('[') && line.trim_end().ends_with(&format!(".{crate_name}]")))
}

fn runs_turmoil_sim(path: &Path) -> bool {
    let small_enough = std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= MAX_SCANNED_FILE_BYTES);
    small_enough
        && std::fs::read_to_string(path).is_ok_and(|source| {
            source.contains(TURMOIL) && detect::source_runs_turmoil_sim(&source)
        })
}
