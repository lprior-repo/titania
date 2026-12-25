use std::path::Path;

use titania_output::text::single_line;
use titania_policy::{PruneReport, prune_expired_exceptions};

use crate::{
    CliDisposition, EXIT_PASS, EXIT_POLICY_ERROR,
    args::{EmitFormat, PruneExceptionsOptions},
    atomic_file, profile_paths,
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
    let exc_path = profile_paths::exceptions_file(root);
    let existing = match profile_paths::read_optional(&exc_path) {
        Ok(existing) => existing,
        Err(error) => {
            return CliDisposition::internal_error(format!(
                "InternalError: cannot read {}: {error}",
                exc_path.display()
            ));
        }
    };
    let report = match prune_expired_exceptions(existing.as_deref().map_or("", |text| text), &today)
    {
        Ok(report) => report,
        Err(error) => {
            return CliDisposition::report(format!("PolicyError: {error}"), EXIT_POLICY_ERROR);
        }
    };
    let needs_write = options.write && existing.is_some() && report.removed_count > 0;
    if let Some(err_disp) = maybe_write_pruned(needs_write, root, &report.rendered_toml) {
        return err_disp;
    }
    render_prune(&report, options.emit())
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
        let text = format!(
            "  - {} ({}) owner={} expired={}",
            entry.rule_id, entry.path, entry.owner, entry.expires_on
        );
        lines.push(format!("{}\n", single_line(&text)));
    }
    lines.concat()
}

fn maybe_write_pruned(write: bool, root: &Path, content: &str) -> Option<CliDisposition> {
    if !write {
        return None;
    }
    let path = profile_paths::exceptions_file(root);
    let written = profile_paths::ensure_inside(root, &path)
        .and_then(|()| atomic_file::write_atomically(&path, content));
    written.err().map(|error| {
        CliDisposition::internal_error(format!(
            "InternalError: cannot write {}: {error}",
            path.display()
        ))
    })
}
