#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use serde_json::{Value, json};
use titania_lanes::production_proof::{VerdictError, decode_verifier_verdict};

fn authentic_shape() -> Value {
    json!({
        "func-details": {},
        "verification-results": {
            "encountered-error": false,
            "encountered-vir-error": false,
            "is-verifying-entire-crate": true,
            "success": true,
            "verified": 3,
            "errors": 0
        },
        "verus": {
            "profile": "release",
            "version": "0.2026.05.05.d03e906",
            "toolchain": "1.95.0-x86_64-unknown-linux-gnu",
            "commit": "d03e9063f15af2b5d1668be45bb7ccd5e8544f4c",
            "platform": { "os": "linux", "arch": "x86_64" }
        }
    })
}

#[test]
fn whole_crate_positive_result_retains_its_verified_count() {
    let document = authentic_shape().to_string();
    let escaped = document.replace("x86_64\"", "\\u007886_64\"");
    assert_eq!(decode_verifier_verdict(escaped.as_bytes()).unwrap(), 3);
}

#[test]
fn positional_arrays_never_substitute_for_a_verdict_object() {
    for (location, value) in [
        ("", json!([{}, {}, {}])),
        ("/func-details", json!([])),
        ("/verification-results", json!([false, false, true, true, 3, 0])),
        ("/verus/platform", json!(["linux", "x86_64"])),
        (
            "/verus",
            json!(["release", "0.2026.05.05.d03e906", "1.95.0-x86_64-unknown-linux-gnu", "d03e9063f15af2b5d1668be45bb7ccd5e8544f4c", {"os":"linux", "arch":"x86_64"}]),
        ),
    ] {
        let mut document = authentic_shape();
        *document.pointer_mut(location).unwrap() = value;
        assert!(
            matches!(
                decode_verifier_verdict(document.to_string().as_bytes()),
                Err(VerdictError::Json(_))
            ),
            "{location}"
        );
    }
}

#[test]
fn duplicate_fields_partial_frames_and_extra_documents_are_denied() {
    let document = authentic_shape().to_string();
    let bogus = [
        document.replacen("\"verified\":3", "\"verified\":3,\"\\u0076erified\":3", 1),
        document.replacen("\"version\":", "\"version\":\"old\",\"version\":", 1),
        document.replacen("\"arch\":", "\"arch\":\"arm\",\"arch\":", 1),
        document.replacen('{', "{\"times-ms\":null,\"times-ms\":null,", 1),
        document.replacen(
            "\"verification-results\":",
            "\"verification-results\":{},\"verification-results\":",
            1,
        ),
        document.replacen("\"verified\":3", "\"verified\":3.0", 1),
        document.replacen("\"errors\":0", "\"errors\":-0", 1),
        document.replacen('{', "{\"times-ms\":1e1000,", 1),
        document.replacen(",\"verified\":3", "", 1),
        format!("{document} {{}}"),
        document.strip_suffix('}').unwrap().to_owned(),
    ];
    for frame in bogus {
        assert_ne!(frame, document);
        assert!(
            matches!(decode_verifier_verdict(frame.as_bytes()), Err(VerdictError::Json(_))),
            "{frame}"
        );
    }
    let invalid = document.replace("\"func-details\":{}", "\"func-details\":{\"bad\":\"§\"}");
    let offset = invalid.find('§').unwrap();
    let mut bytes = invalid.into_bytes();
    bytes[offset] = 0xff;
    assert!(matches!(decode_verifier_verdict(&bytes), Err(VerdictError::Json(_))));
}

#[test]
fn incorrect_tool_identity_and_incomplete_results_are_denied() {
    for field in ["encountered-error", "encountered-vir-error"] {
        let mut document = authentic_shape();
        document["verification-results"][field] = json!(true);
        assert!(
            matches!(
                decode_verifier_verdict(document.to_string().as_bytes()),
                Err(VerdictError::Incomplete)
            ),
            "{field}"
        );
    }
    for (field, value) in [
        ("success", json!(false)),
        ("is-verifying-entire-crate", json!(false)),
        ("verified", json!(0)),
        ("errors", json!(1)),
    ] {
        let mut document = authentic_shape();
        document["verification-results"][field] = value;
        assert!(
            matches!(
                decode_verifier_verdict(document.to_string().as_bytes()),
                Err(VerdictError::Incomplete)
            ),
            "{field}"
        );
    }
    for field in ["profile", "version", "commit", "toolchain", "platform/os", "platform/arch"] {
        let mut document = authentic_shape();
        *document.pointer_mut(&format!("/verus/{field}")).unwrap() = json!("different");
        assert!(
            matches!(
                decode_verifier_verdict(document.to_string().as_bytes()),
                Err(VerdictError::Identity)
            ),
            "{field}"
        );
    }
}
