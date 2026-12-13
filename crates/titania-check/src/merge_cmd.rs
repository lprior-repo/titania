use std::{fs, path::PathBuf};

use titania_output::merge::merge_report_jsons;

use crate::{CliDisposition, args::MergeOptions, filter_cmd::emit_value};

pub(crate) fn run(options: &MergeOptions) -> CliDisposition {
    let contents = match read_reports(&options.reports) {
        Ok(items) => items,
        Err(msg) => return CliDisposition::input_error(msg),
    };
    let merged = match merge_report_jsons(&contents) {
        Ok(value) => value,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    emit_value(&merged, options.emit(), options.out())
}

fn read_reports(paths: &[PathBuf]) -> Result<Vec<String>, String> {
    paths.iter().map(read_single_report).collect()
}

fn read_single_report(path: &PathBuf) -> Result<String, String> {
    fs::read_to_string(path)
        .map_err(|error| format!("InputError: cannot read report {}: {error}", path.display()))
}
