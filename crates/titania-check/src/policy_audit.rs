use std::{fs, io, path::Path};

use titania_policy::{
    PolicyAuditError, PolicyAuditInputs, PolicyAuditReport, PolicyDefaults, audit_policy_files,
};

use crate::{CliDisposition, EXIT_PASS, EXIT_POLICY_ERROR, args::EmitFormat};

pub(crate) fn run(root: &Path, emit: EmitFormat, warn_days: u32) -> CliDisposition {
    let today = match titania_lanes::time_util::utc_today() {
        Ok(today) => today,
        Err(error) => {
            return CliDisposition::internal_error(format!(
                "InternalError: cannot compute UTC date: {error}"
            ));
        }
    };
    let inputs = match read_policy_inputs(root) {
        Ok(inputs) => inputs,
        Err(error) => {
            return CliDisposition::internal_error(format!(
                "InternalError: cannot read policy files: {error}"
            ));
        }
    };
    let defaults = PolicyDefaults::embedded();
    let audit_inputs = PolicyAuditInputs {
        policy: inputs.policy.as_deref(),
        exceptions: inputs.exceptions.as_deref(),
        deny: inputs.deny.as_deref(),
        clippy: inputs.clippy.as_deref(),
    };
    match audit_policy_files(&defaults, audit_inputs, &today, warn_days) {
        Ok(report) => render_report(&report, emit),
        Err(error) => render_error(&error, emit),
    }
}

struct PolicyInputs {
    policy: Option<String>,
    exceptions: Option<String>,
    deny: Option<String>,
    clippy: Option<String>,
}

fn read_policy_inputs(root: &Path) -> Result<PolicyInputs, io::Error> {
    Ok(PolicyInputs {
        policy: read_optional(&root.join(".titania").join("policy.toml"))?,
        exceptions: read_optional(&root.join(".titania").join("exceptions.toml"))?,
        deny: read_optional(&root.join("deny.toml"))?,
        clippy: read_optional(&root.join("clippy.toml"))?,
    })
}

fn read_optional(path: &Path) -> Result<Option<String>, io::Error> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn render_report(report: &PolicyAuditReport, emit: EmitFormat) -> CliDisposition {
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
                "InternalError: cannot serialize policy audit JSON: {error}"
            )),
        },
    }
}

#[derive(serde::Serialize)]
struct PolicyErrorPayload {
    status: &'static str,
    error: String,
}

fn render_error(error: &PolicyAuditError, emit: EmitFormat) -> CliDisposition {
    match emit {
        EmitFormat::Human => {
            CliDisposition::report(format!("PolicyError: {error}"), EXIT_POLICY_ERROR)
        }
        EmitFormat::Json
        | EmitFormat::Sarif
        | EmitFormat::Github
        | EmitFormat::Junit
        | EmitFormat::Markdown
        | EmitFormat::CodeClimate
        | EmitFormat::Checkstyle
        | EmitFormat::Csv
        | EmitFormat::Html => {
            let payload = PolicyErrorPayload { status: "PolicyError", error: error.to_string() };
            match serde_json::to_string(&payload) {
                Ok(json) => CliDisposition::report(json, EXIT_POLICY_ERROR),
                Err(ser_err) => CliDisposition::internal_error(format!(
                    "InternalError: cannot serialize policy error JSON: {ser_err}"
                )),
            }
        }
    }
}

fn render_human(report: &PolicyAuditReport) -> String {
    let mut lines = Vec::with_capacity(report.expiring_soon.len().saturating_add(1));
    lines.push(format!(
        "Policy digest: {}\nAudit date (UTC): {}\nActive exceptions: {}\nExpiring within {} day(s): {}\n",
        report.policy_digest,
        report.today,
        report.active_exception_count,
        report.warn_window_days,
        report.expiring_soon.len(),
    ));
    for exc in &report.expiring_soon {
        lines.push(format!(
            "  - {} ({}) owner={} expires={} ({}d remaining)\n",
            exc.rule_id, exc.path, exc.owner, exc.expires_on, exc.days_remaining
        ));
    }
    lines.concat()
}
