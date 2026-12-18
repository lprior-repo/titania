use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, TableLike};

mod detect;
mod surface;

use surface::{Exposure, Source};

use crate::{Finding, LaneReport, RuleId, RuleIdError};

pub const RULE_TOKIO_WITHOUT_TURMOIL: &str = "ASYNC_TOKIO_WITHOUT_TURMOIL";
pub const RULE_TURMOIL_SIM_MISSING: &str = "ASYNC_TURMOIL_SIM_MISSING";
pub const RULE_TOKIO_CLOCK_NOT_PAUSED: &str = "ASYNC_TOKIO_CLOCK_NOT_PAUSED";

const TOKIO: &str = "tokio";
const TURMOIL: &str = "turmoil";
const RUNTIME_TABLES: &[&str] = &["dependencies"];
const SIMULATION_TABLES: &[&str] = &["dev-dependencies", "dependencies"];
const MAX_SCANNED_FILE_BYTES: u64 = 1_048_576;
const INVALID_MANIFEST: &str = "Cargo.toml is not valid TOML";
const OVERSIZED_SOURCE: &str = "runtime source file is unreadable or larger than 1 MiB";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsyncSimVerdict {
    NoTokio,
    NoTimingSurface,
    Simulated,
    ClockPaused,
    MissingTurmoil,
    MissingSimulation,
    MissingPausedClock,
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
    let crate_dir = root.join(manifest_path.parent().map_or_else(PathBuf::new, Path::to_path_buf));
    let sources = match crate::collect_rust_sources(&crate_dir) {
        Ok(files) => load_sources(&crate_dir, files),
        Err(error) => return AsyncSimVerdict::Unscanned(error.to_string()),
    };
    let Some(sources) = sources else {
        return AsyncSimVerdict::Unscanned(OVERSIZED_SOURCE.to_owned());
    };
    match surface::runtime_exposure(&sources) {
        Exposure::Network => network_verdict(document, &sources),
        Exposure::Clock => clock_verdict(&sources),
        Exposure::Untimed => AsyncSimVerdict::NoTimingSurface,
    }
}

fn network_verdict(document: &DocumentMut, sources: &[Source]) -> AsyncSimVerdict {
    if !declares(document, SIMULATION_TABLES, TURMOIL) {
        AsyncSimVerdict::MissingTurmoil
    } else if sources.iter().any(runs_turmoil_sim) {
        AsyncSimVerdict::Simulated
    } else {
        AsyncSimVerdict::MissingSimulation
    }
}

fn clock_verdict(sources: &[Source]) -> AsyncSimVerdict {
    let deterministic = sources.iter().any(|source| {
        runs_turmoil_sim(source) || detect::source_runs_paused_clock_test(&source.text)
    });
    if deterministic { AsyncSimVerdict::ClockPaused } else { AsyncSimVerdict::MissingPausedClock }
}

type Loaded = (PathBuf, Option<String>);

fn load_sources(crate_dir: &Path, files: Vec<PathBuf>) -> Option<Vec<Source>> {
    let loaded: Vec<Loaded> = files
        .into_iter()
        .map(|path| {
            let text = read_bounded(&crate_dir.join(&path));
            (path, text)
        })
        .collect();
    let runtime_unscanned =
        loaded.iter().any(|(path, text)| text.is_none() && surface::is_runtime_path(path));
    if runtime_unscanned {
        return None;
    }
    Some(
        loaded
            .into_iter()
            .filter_map(|(path, text)| text.map(|text| Source { path, text }))
            .collect(),
    )
}

fn read_bounded(path: &Path) -> Option<String> {
    let small_enough = std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= MAX_SCANNED_FILE_BYTES);
    if !small_enough {
        return None;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return None;
    };
    Some(text)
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
        AsyncSimVerdict::MissingPausedClock => Some(missing_paused_clock(&path, line)?),
        AsyncSimVerdict::Unscanned(reason) => Some(missing_simulation(&path, line, Some(reason))?),
        AsyncSimVerdict::NoTokio
        | AsyncSimVerdict::NoTimingSurface
        | AsyncSimVerdict::Simulated
        | AsyncSimVerdict::ClockPaused => None,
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
        "crate does network I/O on tokio outside tests but declares no turmoil dev-dependency; add `turmoil` under [dev-dependencies] and a deterministic simulation test",
    ))
}

fn missing_paused_clock(path: &str, line: u32) -> Result<Finding, RuleIdError> {
    Ok(Finding::new(
        RuleId::new(RULE_TOKIO_CLOCK_NOT_PAUSED)?,
        path,
        line,
        "crate uses tokio::time outside tests but no live test runs on a paused clock (#[tokio::test(start_paused = true)] or tokio::time::pause()) or in a turmoil simulation",
    ))
}

fn missing_simulation(path: &str, line: u32, reason: Option<&str>) -> Result<Finding, RuleIdError> {
    let base = "crate does network I/O on tokio but no live #[test] runs a turmoil simulation (turmoil::Builder::new() ... sim.run(), not #[ignore])";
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
    let lines: Vec<&str> = content.lines().map(str::trim_start).collect();
    let mut header = "";
    let runtime = lines.iter().position(|line| {
        header = section_header(line).map_or(header, |opened| opened);
        line_declares(line, crate_name) && is_runtime_section(header)
    });
    let index = runtime.or_else(|| lines.iter().position(|line| line_declares(line, crate_name)));
    index.map_or(1, line_number)
}

fn section_header(line: &str) -> Option<&str> {
    line.starts_with('[').then(|| line.trim_end())
}

fn line_number(index: usize) -> u32 {
    u32::try_from(index).map_or(1, |zero_based| zero_based.saturating_add(1))
}

fn is_runtime_section(header: &str) -> bool {
    let table = header.trim_start_matches('[').trim_end_matches(']');
    let table = table.strip_suffix(&format!(".{TOKIO}")).map_or(table, |dotted| dotted);
    RUNTIME_TABLES.iter().any(|runtime| {
        table == *runtime
            || (table.starts_with("target.") && table.ends_with(&format!(".{runtime}")))
    })
}

fn line_declares(line: &str, crate_name: &str) -> bool {
    let quoted = format!("\"{crate_name}\"");
    line.strip_prefix(crate_name).is_some_and(|rest| rest.starts_with([' ', '\t', '=', '.']))
        || (line.contains("package") && line.contains(&quoted))
        || (line.starts_with('[') && line.trim_end().ends_with(&format!(".{crate_name}]")))
}

fn runs_turmoil_sim(source: &Source) -> bool {
    source.text.contains(TURMOIL) && detect::source_runs_turmoil_sim(&source.text)
}
