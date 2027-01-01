use std::collections::HashMap;

use anyhow::{Context, Result};

const MOON_TASKS: &str = include_str!("../../../.moon/tasks/all.yml");

#[derive(Debug)]
struct ParsedTask {
    name: String,
    command: Option<String>,
    toolchains: Vec<String>,
    toolchains_key: bool,
    deps: Vec<String>,
    env: HashMap<String, String>,
    script: Option<String>,
    inputs: Vec<String>,
    outputs: Vec<String>,
    run_in_ci: Option<bool>,
    always_in_ci: bool,
    cache: Option<bool>,
    env_override: Option<bool>,
}
fn parse_task_yaml_clean(text: &str) -> Vec<ParsedTask> {
    let lines: Vec<&str> = text.lines().collect();
    let mut tasks = Vec::new();

    let tasks_start = match (0..lines.len()).find(|&i| lines[i].trim() == "tasks:") {
        Some(idx) => idx + 1,
        None => return tasks,
    };

    let mut block_lines: Vec<(usize, &str)> = Vec::new();
    for idx in tasks_start..lines.len() {
        let line = lines[idx];
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.chars().take_while(|c| *c == ' ').count();
        if indent == 0 {
            break;
        }
        block_lines.push((idx, line));
    }

    let mut sub_blocks: Vec<Vec<(usize, &str)>> = Vec::new();
    for &(idx, line) in &block_lines {
        let trimmed = line.trim();
        let indent = line.chars().take_while(|c| *c == ' ').count();
        if trimmed.starts_with('#') {
            continue;
        }
        if indent == 2 {
            sub_blocks.push(vec![(idx, line)]);
        } else if let Some(last) = sub_blocks.last_mut() {
            last.push((idx, line));
        }
    }

    for sub in &sub_blocks {
        let first_line = sub[0].1;
        let name = first_line.trim().strip_suffix(':').unwrap_or(first_line.trim()).to_string();

        let mut command: Option<String> = None;
        let mut toolchains: Vec<String> = Vec::new();
        let mut toolchains_key: bool = false;
        let mut deps: Vec<String> = Vec::new();
        let mut env = HashMap::new();
        let mut script: Option<String> = None;
        let mut inputs: Vec<String> = Vec::new();
        let mut outputs: Vec<String> = Vec::new();
        let mut run_in_ci: Option<bool> = None;
        let mut always_in_ci = false;
        let mut cache = None;
        let mut env_override = None;
        let mut in_options: bool = false;

        let mut i = 1;
        while i < sub.len() {
            let (_line_idx, line) = sub[i];
            let trimmed = line.trim();
            let field_indent = line.chars().take_while(|c| *c == ' ').count();

            if trimmed.is_empty() {
                i += 1;
                continue;
            }

            if trimmed == "options:" {
                in_options = true;
                i += 1;
                continue;
            }
            if in_options && field_indent == 6 {
                if let Some(val) = trimmed.strip_prefix("runInCI:") {
                    let val = val.trim().trim_matches(['\'', '"']);
                    always_in_ci = val == "always";
                    run_in_ci = Some(always_in_ci || parse_bool(val));
                }
                if let Some(val) = trimmed.strip_prefix("envOverride:") {
                    env_override = Some(parse_bool(val.trim()));
                }
                if let Some(val) = trimmed.strip_prefix("cache:") {
                    cache = Some(parse_bool(val.trim()));
                }
                i += 1;
                continue;
            }
            in_options = false;

            if let Some(val) = trimmed.strip_prefix("command:") {
                command = Some(val.trim().trim_matches('\'').trim_matches('"').to_string());
            } else if trimmed.starts_with("toolchains:") {
                toolchains_key = true;
                let val = trimmed.strip_prefix("toolchains:").unwrap_or("").trim();
                if val.starts_with('[') || !val.is_empty() {
                    toolchains = parse_flow_array(val);
                } else {
                    i += 1;
                    while i < sub.len() {
                        let (_, next_line) = sub[i];
                        let next_indent = next_line.chars().take_while(|c| *c == ' ').count();
                        let next_trimmed = next_line.trim();
                        if next_trimmed.is_empty() {
                            i += 1;
                            continue;
                        }
                        if next_indent <= field_indent {
                            break;
                        }
                        if next_trimmed.starts_with("- ") {
                            let tc = next_trimmed
                                .strip_prefix("- ")
                                .unwrap_or(next_trimmed)
                                .trim()
                                .trim_matches('\'')
                                .trim_matches('"')
                                .to_string();
                            if !tc.is_empty() {
                                toolchains.push(tc);
                            }
                        }
                        i += 1;
                    }
                    continue;
                }
            } else if let Some(val) = trimmed.strip_prefix("deps:") {
                let value = val.trim();
                if !value.is_empty() {
                    deps = parse_flow_deps(value);
                } else {
                    i += 1;
                    while i < sub.len() {
                        let (_, next_line) = sub[i];
                        let next_indent = next_line.chars().take_while(|c| *c == ' ').count();
                        let next_trimmed = next_line.trim();
                        if next_trimmed.is_empty() {
                            i += 1;
                            continue;
                        }
                        if next_indent <= field_indent {
                            break;
                        }
                        if next_trimmed.starts_with("- ") {
                            let dep = next_trimmed
                                .strip_prefix("- ")
                                .unwrap_or(next_trimmed)
                                .trim()
                                .trim_matches('\'')
                                .trim_matches('"')
                                .to_string();
                            deps.push(dep);
                        }
                        i += 1;
                    }
                    continue;
                }
            } else if let Some(val) = trimmed.strip_prefix("script:") {
                let raw_value = val.trim();
                if matches!(raw_value, ">-" | ">" | "|-" | "|") {
                    let (block_script, next_index) = parse_block_scalar(sub, i + 1, field_indent);
                    script = Some(block_script);
                    i = next_index;
                    continue;
                }
                script = Some(raw_value.trim_matches('\'').trim_matches('"').to_string());
            } else if trimmed == "env:" {
                let _block_indent = field_indent + 2;
                i += 1;
                while i < sub.len() {
                    let (_, next_line) = sub[i];
                    let next_indent = next_line.chars().take_while(|c| *c == ' ').count();
                    let next_trimmed = next_line.trim();
                    if next_trimmed.is_empty() {
                        i += 1;
                        continue;
                    }
                    if next_indent <= field_indent {
                        break;
                    }
                    if let Some(kv) = next_trimmed.split_once(':') {
                        let key = kv.0.trim().to_string();
                        let val = kv.1.trim().trim_matches('\'').trim_matches('"').to_string();
                        drop(env.insert(key, val));
                    }
                    i += 1;
                }
                continue;
            } else if trimmed == "inputs:" {
                i += 1;
                while i < sub.len() {
                    let (_, next_line) = sub[i];
                    let next_indent = next_line.chars().take_while(|c| *c == ' ').count();
                    let next_trimmed = next_line.trim();
                    if next_trimmed.is_empty() {
                        i += 1;
                        continue;
                    }
                    if next_indent <= field_indent {
                        break;
                    }
                    if next_trimmed.starts_with("- ") {
                        let item = next_trimmed
                            .strip_prefix("- ")
                            .unwrap_or(next_trimmed)
                            .trim()
                            .trim_matches('\'')
                            .trim_matches('"')
                            .to_string();
                        inputs.push(item);
                    }
                    i += 1;
                }
                continue;
            } else if trimmed == "outputs:" {
                i += 1;
                while i < sub.len() {
                    let (_, next_line) = sub[i];
                    let next_indent = next_line.chars().take_while(|c| *c == ' ').count();
                    let next_trimmed = next_line.trim();
                    if next_trimmed.is_empty() {
                        i += 1;
                        continue;
                    }
                    if next_indent <= field_indent {
                        break;
                    }
                    if next_trimmed.starts_with("- ") {
                        let item = next_trimmed
                            .strip_prefix("- ")
                            .unwrap_or(next_trimmed)
                            .trim()
                            .trim_matches('\'')
                            .trim_matches('"')
                            .to_string();
                        outputs.push(item);
                    }
                    i += 1;
                }
                continue;
            }

            i += 1;
        }

        tasks.push(ParsedTask {
            name,
            command,
            toolchains,
            toolchains_key,
            deps,
            env,
            script,
            inputs,
            outputs,
            run_in_ci,
            always_in_ci,
            cache,
            env_override,
        });
    }

    tasks
}

fn parse_block_scalar(sub: &[(usize, &str)], start: usize, field_indent: usize) -> (String, usize) {
    let mut lines = Vec::new();
    let mut index = start;
    while index < sub.len() {
        let (_, line) = sub[index];
        let indent = line.chars().take_while(|c| *c == ' ').count();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            index += 1;
            continue;
        }
        if indent <= field_indent {
            break;
        }
        lines.push(trimmed.to_string());
        index += 1;
    }
    (lines.join("\n"), index)
}

fn parse_flow_array(s: &str) -> Vec<String> {
    let inner = s.trim().strip_prefix('[').unwrap_or(s).strip_suffix(']').unwrap_or(s);
    inner
        .split(',')
        .map(|v| v.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|v| !v.is_empty())
        .collect()
}

fn parse_flow_deps(s: &str) -> Vec<String> {
    let inner = s.trim().strip_prefix('[').unwrap_or(s).strip_suffix(']').unwrap_or(s);
    inner
        .split(',')
        .map(|v| v.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|v| !v.is_empty())
        .collect()
}

fn parse_bool(s: &str) -> bool {
    matches!(s.to_lowercase().as_str(), "true" | "yes" | "1")
}

const REQUIRED_TASKS: &[&str] = &[
    "titania-fmt",
    "titania-compile",
    "titania-clippy",
    "titania-ast-grep",
    "titania-dylint",
    "titania-panic-scan",
    "titania-policy-scan",
    "titania-test",
    "titania-deny",
    "titania-build",
    "gate-edit",
    "gate-prepush",
    "gate-release",
];

const LANE_COMMANDS: &[(&str, &str)] = &[
    ("titania-fmt", "cargo run --frozen --quiet -p titania-check -- run-lane fmt"),
    (
        "titania-compile",
        "CARGO_TARGET_DIR=\".titania/cache/compile\" cargo run --frozen --quiet -p titania-check -- run-lane compile",
    ),
    (
        "titania-clippy",
        "CARGO_TARGET_DIR=\".titania/cache/clippy\" cargo run --frozen --quiet -p titania-check -- run-lane clippy",
    ),
    ("titania-ast-grep", "cargo run --frozen --quiet -p titania-check -- run-lane ast-grep"),
    (
        "titania-dylint",
        "PATH=\"$HOME/.local/share/mise/shims:$HOME/.cargo/bin:$PATH\" CARGO_TARGET_DIR=\".titania/cache/dylint\" cargo run --frozen --quiet -p titania-check -- run-lane dylint",
    ),
    ("titania-panic-scan", "cargo run --frozen --quiet -p titania-check -- run-lane panic-scan"),
    ("titania-policy-scan", "cargo run --frozen --quiet -p titania-check -- run-lane policy-scan"),
    (
        "titania-test",
        "CARGO_TARGET_DIR=\".titania/cache/test\" cargo run --frozen --quiet -p titania-check -- run-lane test",
    ),
    ("titania-deny", "cargo run --frozen --quiet -p titania-check -- run-lane deny"),
    (
        "titania-build",
        "CARGO_TARGET_DIR=\".titania/cache/release\" cargo run --frozen --quiet -p titania-check -- run-lane build",
    ),
];

const HEAVY_TARGET_DIRS: &[(&str, &str)] =
    &[("titania-build", ".titania/cache/release"), ("titania-dylint", ".titania/cache/dylint")];

const GATE_COMMANDS: &[(&str, &str)] = &[("gate-edit", "edit"), ("gate-prepush", "prepush")];

const RUST_TOOLCHAIN_TASKS: &[&str] = &[
    "titania-fmt",
    "titania-compile",
    "titania-clippy",
    "titania-dylint",
    "titania-test",
    "titania-build",
];

const NO_TOOLCHAIN_TASKS: &[&str] =
    &["titania-ast-grep", "titania-panic-scan", "titania-policy-scan", "titania-deny"];

const GATE_NO_TOOLCHAIN_TASKS: &[&str] = &["gate-edit", "gate-prepush", "gate-release"];

const COMPILE_DEPS: &[&str] = &["titania-clippy", "titania-test", "titania-build"];

#[test]
fn cargo_workers_require_hermetic_setup_in_both_graphs() -> Result<()> {
    let template = include_str!("../../../titania/template/.moon/tasks/all.yml");
    for (graph, is_template) in [(MOON_TASKS, false), (template, true)] {
        let tasks = parse_task_yaml_clean(graph);
        let lookup = |name: &str| {
            tasks.iter().find(|task| task.name == name).with_context(|| format!("missing {name}"))
        };
        let setup = lookup("setup-hermetic")?;
        assert!(setup.script.as_deref().is_some_and(|s| s.contains("setup-hermetic")));
        for name in ["titania-compile", "titania-deny", "titania-policy-scan"]
            .into_iter()
            .chain(COMPILE_DEPS.iter().copied())
        {
            let task = lookup(name)?;
            let dependency =
                if COMPILE_DEPS.contains(&name) { "~:titania-compile" } else { "~:setup-hermetic" };
            assert_eq!(task.deps, [dependency], "wrong prerequisite for {name}");
            assert_eq!(task.env_override, Some(true), "inherited homes would override {name}");
            if is_template && !matches!(name, "titania-deny" | "titania-policy-scan") {
                let target = match name {
                    "titania-build" => "release",
                    _ => name.strip_prefix("titania-").context("missing task prefix")?,
                };
                let expected = format!("$workspaceRoot/.titania/cache/{target}");
                assert_eq!(task.env.get("CARGO_TARGET_DIR"), Some(&expected), "{name}");
                assert_eq!(task.env.len(), 3, "unexpected environment for {name}");
            } else {
                assert_eq!(task.env.len(), 2, "unexpected environment for {name}");
            }
            for (key, suffix) in [("CARGO_HOME", "cargo-home"), ("RUSTUP_HOME", "rustup-home")] {
                let expected = format!("$workspaceRoot/.titania/hermetic/{suffix}");
                assert_eq!(task.env.get(key), Some(&expected), "{name} must isolate {key}");
            }
        }
    }
    Ok(())
}

const GATE_DEPS: &[(&str, &[&str])] = &[
    (
        "gate-edit",
        &[
            "titania-fmt",
            "titania-compile",
            "titania-clippy",
            "titania-ast-grep",
            "titania-dylint",
            "titania-panic-scan",
            "titania-policy-scan",
        ],
    ),
    ("gate-prepush", &["gate-edit", "titania-test", "titania-deny"]),
    ("gate-release", &["gate-prepush", "titania-build"]),
];

const LANE_INPUTS: &[(&str, &[&str])] = &[
    (
        "titania-fmt",
        &[
            "@globs(sources)",
            "rustfmt.toml",
            ".titania/**",
            "!.titania/cache/**",
            "!.titania/out/**",
        ],
    ),
    (
        "titania-compile",
        &["@globs(sources)", "Cargo.toml", "Cargo.lock", ".cargo/**", "rust-toolchain.toml"],
    ),
    (
        "titania-clippy",
        &[
            "@globs(sources)",
            "clippy.toml",
            "Cargo.toml",
            ".titania/**",
            "!.titania/cache/**",
            "!.titania/out/**",
        ],
    ),
    ("titania-ast-grep", &["@globs(sources)"]),
    ("titania-dylint", &["@globs(sources)"]),
    ("titania-panic-scan", &["@globs(sources)"]),
    (
        "titania-policy-scan",
        &[
            "@globs(sources)",
            "@globs(tests)",
            "Cargo.toml",
            "**/Cargo.toml",
            ".cargo/**",
            ".titania/**",
            "!.titania/cache/**",
            "!.titania/out/**",
        ],
    ),
    ("titania-test", &["@globs(sources)", "@globs(tests)"]),
    ("titania-deny", &["@globs(sources)", "Cargo.lock", "deny.toml"]),
    ("titania-build", &["@globs(sources)"]),
];

const LANE_OUTPUTS: &[(&str, &[&str])] = &[
    (
        "titania-fmt",
        &[
            ".titania/out/edit/fmt.json",
            ".titania/out/prepush/fmt.json",
            ".titania/out/release/fmt.json",
        ],
    ),
    (
        "titania-compile",
        &[
            ".titania/out/edit/compile.json",
            ".titania/out/prepush/compile.json",
            ".titania/out/release/compile.json",
        ],
    ),
    (
        "titania-clippy",
        &[
            ".titania/out/edit/clippy.json",
            ".titania/out/prepush/clippy.json",
            ".titania/out/release/clippy.json",
        ],
    ),
    (
        "titania-ast-grep",
        &[
            ".titania/out/edit/ast-grep.json",
            ".titania/out/prepush/ast-grep.json",
            ".titania/out/release/ast-grep.json",
        ],
    ),
    (
        "titania-dylint",
        &[
            ".titania/out/edit/dylint.json",
            ".titania/out/prepush/dylint.json",
            ".titania/out/release/dylint.json",
        ],
    ),
    (
        "titania-panic-scan",
        &[
            ".titania/out/edit/panic-scan.json",
            ".titania/out/prepush/panic-scan.json",
            ".titania/out/release/panic-scan.json",
        ],
    ),
    (
        "titania-policy-scan",
        &[
            ".titania/out/edit/policy-scan.json",
            ".titania/out/prepush/policy-scan.json",
            ".titania/out/release/policy-scan.json",
        ],
    ),
    ("titania-test", &[".titania/out/prepush/test.json", ".titania/out/release/test.json"]),
    ("titania-deny", &[".titania/out/prepush/deny.json", ".titania/out/release/deny.json"]),
    ("titania-build", &[".titania/out/release/build.json"]),
];

const LANE_EMPTY_ENV: &[&str] = &["titania-dylint"];

const VET_INPUTS: &[&str] = &["Cargo.lock", "supply-chain/**"];

const GEIGER_FIRST_PARTY_MANIFESTS: &[&str] = &[
    "crates/titania-aggregate/Cargo.toml",
    "crates/titania-check/Cargo.toml",
    "crates/titania-core/Cargo.toml",
    "crates/titania-lanes/Cargo.toml",
    "crates/titania-output/Cargo.toml",
    "crates/titania-policy/Cargo.toml",
];

#[test]
fn v1_moon_tasks() -> Result<()> {
    assert!(
        !MOON_TASKS.is_empty(),
        "include_str!(../../../.moon/tasks/all.yml) returned empty string"
    );

    let tasks = parse_task_yaml_clean(MOON_TASKS);

    assert!(MOON_TASKS.contains("\ntasks:\n"), "all.yml must define the top-level `tasks:` map");
    assert!(
        MOON_TASKS.contains("    - '.titania/profiles/**'"),
        "sources fileGroup must hash stable Titania policy profiles"
    );
    let mut in_outputs_section = false;
    let mut in_inputs_section = false;
    for line in MOON_TASKS.lines() {
        let trimmed = line.trim_start();
        if line.starts_with("  ")
            && !line.starts_with("    ")
            && trimmed.ends_with(":")
            && !trimmed.contains(" ")
        {
            in_outputs_section = false;
            in_inputs_section = false;
        }
        if trimmed == "inputs:" {
            in_inputs_section = true;
            in_outputs_section = false;
            continue;
        }
        if trimmed == "outputs:" {
            in_outputs_section = true;
            in_inputs_section = false;
            continue;
        }
        if in_outputs_section {
            continue;
        }
        if !in_inputs_section {
            continue;
        }
        if !trimmed.starts_with("- '") {
            continue;
        }
        if trimmed.starts_with("- '!.") {
            continue;
        }
        assert!(
            !trimmed.contains(".titania/cache") && !trimmed.contains(".titania/out"),
            "Moon fileGroups/task inputs must not include Titania runtime paths: {trimmed}"
        );
    }
    let parsed_names: Vec<&str> = tasks.iter().map(|t| t.name.as_str()).collect();
    for required in REQUIRED_TASKS {
        assert!(
            parsed_names.iter().any(|n| *n == *required),
            "task '{required}' must be present in the `tasks:` map (found {parsed_names:?})"
        );
    }

    let task_map: std::collections::HashMap<&str, &ParsedTask> =
        tasks.iter().map(|t| (t.name.as_str(), t)).collect();

    let verifier_command =
        "cargo run --frozen --quiet -p titania-check -- verify-production-proofs";
    let verifier = task_map.get("verus").context("missing production proof task")?;
    assert!(verifier.always_in_ci, "unaffected changes must not skip the production proof");
    assert_eq!(verifier.cache, Some(false), "a prior proof must not satisfy CI");
    assert_eq!(verifier.command.as_deref(), Some(verifier_command));
    let supporting = task_map.get("verus-supporting").context("missing supporting proof task")?;
    assert_eq!(supporting.run_in_ci, Some(false));
    let ci = task_map.get("ci").context("missing CI task")?;
    assert!(!ci.deps.iter().any(|dep| dep.ends_with(":verus-supporting")));
    let release = task_map.get("gate-release").context("missing release gate")?;
    let expected = format!(
        "cargo run --frozen --quiet -p titania-check -- aggregate --scope release\n&&\n{verifier_command}"
    );
    assert_eq!(release.script.as_deref(), Some(expected.as_str()));
    assert_eq!(release.cache, Some(false), "a prior proof must not authorize release");

    let sim_example =
        task_map.get("sim-example").context("root Moon task 'sim-example' must be present")?;
    assert_eq!(
        sim_example.command.as_deref(),
        Some("cargo test --locked --manifest-path examples/turmoil-echo/Cargo.toml"),
        "sim-example must run the turmoil example's simulation tests"
    );
    assert_eq!(sim_example.run_in_ci, Some(true));
    assert!(
        ci.deps.contains(&"~:sim-example".to_owned()),
        "ci must run the turmoil simulation example (got: {:?})",
        ci.deps
    );

    let vet_task = task_map.get("vet").context("root Moon task 'vet' must be present")?;
    assert_eq!(
        vet_task.command.as_deref(),
        Some("cargo vet"),
        "vet task must run cargo vet exactly (got: {:?})",
        vet_task.command
    );
    assert!(vet_task.toolchains_key, "vet task must declare a Rust toolchain");
    assert_eq!(
        vet_task.toolchains.as_slice(),
        &["rust"],
        "vet task must use exactly toolchains: [rust]"
    );
    assert_eq!(vet_task.run_in_ci, Some(true), "vet task must have options.runInCI: true");
    assert_eq!(
        vet_task.inputs.as_slice(),
        VET_INPUTS,
        "vet task must hash exactly Cargo.lock and supply-chain audits"
    );

    let geiger_task = task_map.get("geiger").context("root Moon task 'geiger' must be present")?;
    let geiger_script = geiger_task.script.as_deref().context("geiger task must use script")?;
    for manifest in GEIGER_FIRST_PARTY_MANIFESTS {
        let expected = format!("--manifest-path \"$MOON_WORKSPACE_ROOT/{manifest}\"");
        assert!(
            geiger_script.contains(&expected),
            "geiger script must inspect first-party manifest {manifest}; script:\n{geiger_script}"
        );
    }
    assert_eq!(
        geiger_script.matches("--forbid-only").count(),
        GEIGER_FIRST_PARTY_MANIFESTS.len(),
        "each first-party cargo-geiger invocation must include --forbid-only; script:\n{geiger_script}"
    );

    for composite in ["ci", "pre-push"] {
        let task = task_map
            .get(composite)
            .with_context(|| format!("root Moon composite task '{composite}' must be present"))?;
        for dep in ["~:vet", "~:geiger"] {
            assert!(
                task.deps.contains(&dep.to_string()),
                "root Moon composite task '{composite}' must depend on {dep} (got: {:?})",
                task.deps
            );
        }
    }

    for (task_name, expected_cmd) in LANE_COMMANDS {
        let task = task_map
            .get(*task_name)
            .with_context(|| format!("lane task '{task_name}' not found in parsed tasks"))?;
        assert_eq!(
            task.command.as_deref(),
            Some(*expected_cmd),
            "lane '{task_name}' must have command '{expected_cmd}' (got: {:?})",
            task.command
        );
    }

    for (task_name, target_dir) in HEAVY_TARGET_DIRS {
        let task = task_map
            .get(*task_name)
            .with_context(|| format!("heavy lane task '{task_name}' not found"))?;
        let execution = task
            .command
            .as_deref()
            .or(task.script.as_deref())
            .with_context(|| format!("heavy lane task '{task_name}' must be executable"))?;
        let expected = format!("CARGO_TARGET_DIR=\"{target_dir}\"");
        assert!(
            execution.contains(&expected),
            "heavy lane '{task_name}' must isolate Cargo output in {target_dir}; got: {execution}"
        );
        assert_eq!(
            execution.matches("CARGO_TARGET_DIR=").count(),
            1,
            "heavy lane '{task_name}' must set exactly one target directory; got: {execution}"
        );
    }
    assert_eq!(
        HEAVY_TARGET_DIRS
            .iter()
            .map(|(_, target_dir)| *target_dir)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        HEAVY_TARGET_DIRS.len(),
        "heavy lane target directories must be pairwise distinct"
    );

    let policy_scan =
        task_map.get("titania-policy-scan").context("lane task 'titania-policy-scan' not found")?;
    assert_eq!(
        policy_scan.env.get("CARGO_HOME").map(String::as_str),
        Some("$workspaceRoot/.titania/hermetic/cargo-home")
    );
    assert_eq!(
        policy_scan.env.get("RUSTUP_HOME").map(String::as_str),
        Some("$workspaceRoot/.titania/hermetic/rustup-home")
    );
    assert!(
        !MOON_TASKS.contains("${workspace.root}"),
        "unsupported workspace.root interpolation must not appear"
    );

    for (gate_name, scope) in GATE_COMMANDS {
        let task = task_map
            .get(*gate_name)
            .with_context(|| format!("gate task '{gate_name}' not found in parsed tasks"))?;
        let expected_cmd =
            format!("cargo run --frozen --quiet -p titania-check -- aggregate --scope {scope}");
        assert_eq!(
            task.command.as_deref(),
            Some(expected_cmd.as_str()),
            "gate '{gate_name}' must have command '{expected_cmd}' (got: {:?})",
            task.command
        );
    }

    for task_name in RUST_TOOLCHAIN_TASKS {
        let task =
            task_map.get(*task_name).with_context(|| format!("task '{task_name}' not found"))?;
        assert!(
            task.toolchains_key,
            "lane task '{task_name}' must have a `toolchains:` key present (got: {:?})",
            task.toolchains
        );
        assert_eq!(
            task.toolchains.as_slice(),
            &["rust"],
            "lane task '{task_name}' must have `toolchains: [rust]` (got: {:?})",
            task.toolchains
        );
    }

    for task_name in NO_TOOLCHAIN_TASKS {
        let task =
            task_map.get(*task_name).with_context(|| format!("task '{task_name}' not found"))?;
        assert!(
            !task.toolchains_key,
            "lane task '{task_name}' must NOT have a `toolchains:` key (got: {:?})",
            task.toolchains
        );
    }
    for task_name in GATE_NO_TOOLCHAIN_TASKS {
        let task = task_map
            .get(*task_name)
            .with_context(|| format!("gate task '{task_name}' not found"))?;
        assert!(
            !task.toolchains_key,
            "gate task '{task_name}' must NOT have a `toolchains:` key (got: {:?})",
            task.toolchains
        );
    }

    for task_name in COMPILE_DEPS {
        let task =
            task_map.get(*task_name).with_context(|| format!("task '{task_name}' not found"))?;
        let expected = vec!["~:titania-compile".to_string()];
        assert_eq!(
            task.deps, expected,
            "task '{task_name}' must have exactly `~:titania-compile` dep (got: {:?})",
            task.deps
        );
    }

    for (gate_name, expected_deps) in GATE_DEPS {
        let task = task_map
            .get(*gate_name)
            .with_context(|| format!("gate task '{gate_name}' not found"))?;
        let expected_dep_strings: Vec<String> =
            expected_deps.iter().map(|d| format!("~:{d}")).collect();
        for dep in &expected_dep_strings {
            assert!(
                task.deps.contains(dep),
                "gate '{gate_name}' deps must include '{dep}' (got: {:?})",
                task.deps
            );
        }
        assert_eq!(
            task.deps.len(),
            expected_deps.len(),
            "gate '{gate_name}' must have exactly {} deps (got {}): {:?}",
            expected_deps.len(),
            task.deps.len(),
            task.deps
        );
    }
    for task_name in GATE_NO_TOOLCHAIN_TASKS {
        let task = task_map
            .get(*task_name)
            .with_context(|| format!("gate task '{task_name}' not found"))?;
        assert!(
            task.env.is_empty(),
            "gate '{task_name}' must have NO env vars (got: {:?})",
            task.env
        );
        assert!(
            task.inputs.is_empty(),
            "gate '{task_name}' must have NO inputs (got: {:?})",
            task.inputs
        );
        assert!(
            task.outputs.is_empty(),
            "gate '{task_name}' must have NO outputs (got: {:?})",
            task.outputs
        );
    }

    for task_name in REQUIRED_TASKS {
        let task =
            task_map.get(*task_name).with_context(|| format!("task '{task_name}' not found"))?;
        assert!(
            task.command.is_some() || task.script.is_some(),
            "task '{task_name}' must have a `command:` or `script:` field"
        );
    }

    for task_name in LANE_EMPTY_ENV {
        let task =
            task_map.get(*task_name).with_context(|| format!("task '{task_name}' not found"))?;
        assert!(
            task.env.is_empty(),
            "task '{task_name}' must use inline shell exports, not YAML env vars (got: {:?})",
            task.env
        );
    }

    for (task_name, expected_inputs) in LANE_INPUTS {
        let task =
            task_map.get(*task_name).with_context(|| format!("task '{task_name}' not found"))?;
        for expected in *expected_inputs {
            assert!(
                task.inputs.contains(&expected.to_string()),
                "task '{task_name}' inputs must include '{expected}' (got: {:?})",
                task.inputs
            );
        }
        assert!(
            task.inputs
                .iter()
                .all(|input| !input.starts_with(".titania/cache")
                    && !input.starts_with(".titania/out")),
            "task '{task_name}' inputs must not hash volatile Titania output/cache paths (got: {:?})",
            task.inputs
        );
        assert_eq!(
            task.inputs.len(),
            expected_inputs.len(),
            "task '{task_name}' must have exactly {} inputs (got {}): {:?}",
            expected_inputs.len(),
            task.inputs.len(),
            task.inputs
        );
    }

    for (task_name, expected_outputs) in LANE_OUTPUTS {
        let task =
            task_map.get(*task_name).with_context(|| format!("task '{task_name}' not found"))?;
        for expected in *expected_outputs {
            assert!(
                task.outputs.contains(&expected.to_string()),
                "task '{task_name}' outputs must include '{expected}' (got: {:?})",
                task.outputs
            );
        }
        assert_eq!(
            task.outputs.len(),
            expected_outputs.len(),
            "task '{task_name}' must have exactly {} outputs (got {}): {:?}",
            expected_outputs.len(),
            task.outputs.len(),
            task.outputs
        );
    }

    for task_name in REQUIRED_TASKS {
        let task =
            task_map.get(*task_name).with_context(|| format!("task '{task_name}' not found"))?;
        assert!(
            task.run_in_ci == Some(true),
            "task '{name}' must have `options.runInCI: true` (got: {:?})",
            task.run_in_ci,
            name = task_name
        );
    }

    Ok(())
}
