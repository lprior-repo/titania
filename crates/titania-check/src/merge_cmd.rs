use std::path::PathBuf;

use titania_output::merge::merge_report_jsons;

use crate::{
    CliDisposition,
    args::MergeOptions,
    filter_cmd::emit_value,
    report_io::{ReportReadError, read_report},
};

pub(crate) fn run(options: &MergeOptions) -> CliDisposition {
    let contents = match read_reports(&options.reports) {
        Ok(items) => items,
        Err(error) => return CliDisposition::input_error(error.to_string()),
    };
    let merged = match merge_report_jsons(&contents) {
        Ok(value) => value,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    emit_value(&merged, options.emit(), options.out())
}

fn read_reports(paths: &[PathBuf]) -> Result<Vec<String>, ReportReadError> {
    paths.iter().map(|path| read_report(path)).collect()
}
