use std::{fs, io::Write, path::Path};

use titania_policy::{ExceptionDraft, build_exception_toml};

use crate::{CliDisposition, EXIT_PASS, args::InitExceptionOptions, profile_paths};

pub(crate) fn run(root: &Path, options: &InitExceptionOptions) -> CliDisposition {
    let today = match titania_lanes::time_util::utc_today() {
        Ok(today) => today,
        Err(error) => {
            return CliDisposition::internal_error(format!(
                "InternalError: cannot compute UTC date: {error}"
            ));
        }
    };
    let draft = ExceptionDraft {
        rule_id: &options.rule_id,
        path: &options.path,
        owner: &options.owner,
        reason: &options.reason,
        review: &options.review,
        days: options.days,
    };
    let toml = match build_exception_toml(&draft, &today) {
        Ok(text) => text,
        Err(error) => return CliDisposition::input_error(format!("InputError: {error}")),
    };
    if options.write {
        return append_exception_file(root, &toml);
    }
    CliDisposition::report(toml, EXIT_PASS)
}

fn append_exception_file(root: &Path, toml: &str) -> CliDisposition {
    let path = profile_paths::exceptions_file(root);
    if let Some(parent) = path.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return CliDisposition::internal_error(format!(
            "InternalError: cannot create {}: {error}",
            parent.display()
        ));
    }
    let mut file = match fs::OpenOptions::new().create(true).append(true).open(&path) {
        Ok(file) => file,
        Err(error) => {
            return CliDisposition::internal_error(format!(
                "InternalError: cannot open {}: {error}",
                path.display()
            ));
        }
    };
    if let Err(error) = write!(file, "\n{toml}") {
        return CliDisposition::internal_error(format!(
            "InternalError: cannot write {}: {error}",
            path.display()
        ));
    }
    CliDisposition::report(format!("Appended exception entry to {}", path.display()), EXIT_PASS)
}
