use std::{fs, io, path::Path};

use titania_policy::{PruneReport, prune_expired_exceptions};

use crate::{
    CliDisposition, EXIT_PASS, EXIT_POLICY_ERROR,
    args::{EmitFormat, PruneExceptionsOptions},
};

pub(crate) fn run(root: &Path, options: PruneExceptionsOptions) -> CliDisposition {
    let today = match titania_lanes::time_util::utc_today() {
        Ok(today) => today,
        Err(error) => {
            return CliDisposition::internal_error(format!(
                "InternalError: cannot compute UTC date: {error}"
            ));
        }
    };
    let exc_path = root.join(".titania").join("exceptions.toml");
    let content = match read_optional(&exc_path) {
        Ok(Some(text)) => text,
        Ok(None) => String::new(),
        Err(error) => {
            return CliDisposition::internal_error(format!(
                "InternalError: cannot read {}: {error}",
                exc_path.display()
            ));
        }
    };
    let report = match prune_expired_exceptions(&content, &today) {
        Ok(report) => report,
        Err(error) => {
            return CliDisposition::report(format!("PolicyError: {error}"), EXIT_POLICY_ERROR);
        }
    };
    if let Some(err_disp) = maybe_write_pruned(options.write, &exc_path, &report.rendered_toml) {
        return err_disp;
    }
    render_prune(&report, options.emit())
}

fn read_optional(path: &Path) -> Result<Option<String>, io::Error> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn render_prune(report: &PruneReport, emit: EmitFormat) -> CliDisposition {
    match emit {
        EmitFormat::Human => CliDisposition::report(render_human(report), EXIT_PASS),
        EmitFormat::Json
        | EmitFormat::Sarif
        | EmitFormat::Github
        | EmitFormat::Junit
        | EmitFormat::Markdown
        | EmitFormat::CodeClimate
        | EmitFormat::Checkstyle
        | EmitFormat::Csv
        | EmitFormat::Html => match serde_json::to_string_pretty(report) {
            Ok(json) => CliDisposition::report(json, EXIT_PASS),
            Err(error) => CliDisposition::internal_error(format!(
                "InternalError: cannot serialize prune JSON: {error}"
            )),
        },
    }
}

fn render_human(report: &PruneReport) -> String {
    let mut lines = vec![format!(
        "Prune date (UTC): {}\nKept exceptions: {}\nRemoved expired exceptions: {}\n",
        report.today, report.kept_count, report.removed_count,
    )];
    for entry in &report.removed {
        lines.push(format!(
            "  - {} ({}) owner={} expired={}\n",
            entry.rule_id, entry.path, entry.owner, entry.expires_on
        ));
    }
    lines.concat()
}

fn maybe_write_pruned(write: bool, path: &Path, content: &str) -> Option<CliDisposition> {
    if !write {
        return None;
    }
    fs::write(path, content).err().map(|error| {
        CliDisposition::internal_error(format!(
            "InternalError: cannot write {}: {error}",
            path.display()
        ))
    })
}
