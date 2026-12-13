use titania_output::verify_receipt::{
    ReceiptExpectations, render_verification_human, verify_receipt_value,
};

use crate::{
    CliDisposition, EXIT_PASS, EXIT_REJECT,
    args::{EmitFormat, VerifyReceiptOptions},
    report_io::{InputRole, read_json},
};

pub(crate) fn run(options: &VerifyReceiptOptions) -> CliDisposition {
    let report = match read_json(InputRole::Report, &options.report) {
        Ok(value) => value,
        Err(error) => return CliDisposition::input_error(error.to_string()),
    };
    let expectations = ReceiptExpectations {
        policy: options.expect_policy_digest.clone(),
        source: options.expect_source_digest.clone(),
        toolchain: options.expect_toolchain_digest.clone(),
    };
    let verification = verify_receipt_value(&report, &expectations);
    let exit_code = if verification.valid { EXIT_PASS } else { EXIT_REJECT };
    match options.emit() {
        EmitFormat::Human => {
            CliDisposition::report(render_verification_human(&verification), exit_code)
        }
        EmitFormat::Json
        | EmitFormat::Sarif
        | EmitFormat::Github
        | EmitFormat::Junit
        | EmitFormat::Markdown
        | EmitFormat::CodeClimate
        | EmitFormat::Checkstyle
        | EmitFormat::Csv
        | EmitFormat::Html => render_json(&verification, exit_code),
    }
}

fn render_json(
    verification: &titania_output::verify_receipt::ReceiptVerification,
    exit_code: u8,
) -> CliDisposition {
    match serde_json::to_string_pretty(verification) {
        Ok(json) => CliDisposition::report(json, exit_code),
        Err(error) => CliDisposition::internal_error(format!(
            "InternalError: cannot serialize receipt verification: {error}"
        )),
    }
}
