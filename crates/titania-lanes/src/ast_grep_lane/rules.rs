#[cfg(test)]
mod detector_tests;
mod detectors;
mod filters;

use titania_core::{FindingEffect, RepairHint, WorkspacePath};

use super::{engine::AstEngine, span::MatchSite};

type EngineDetector = fn(&AstEngine) -> Vec<MatchSite>;

type TextDetector = fn(&str) -> Vec<MatchSite>;

#[derive(Debug, Clone, Copy)]
pub(super) struct RuleDef {
    pub(super) id: &'static str,
    pub(super) family: RuleFamily,
    pub(super) message: &'static str,
    pub(super) effect: FindingEffect,
    pub(super) repair: RepairKind,
    scope: RuleScope,
    pub(super) detect: Detector,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Detector {
    Engine(EngineDetector),
    String(TextDetector),
}

impl Detector {
    pub(super) fn run(self, engine: &AstEngine) -> Vec<MatchSite> {
        match self {
            Self::Engine(detect) => detect(engine),
            Self::String(detect) => detect(engine.code_only()),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum RepairKind {
    None,
    RemoveAllowAttribute,
    ReplaceDependency,
    RequiresHumanReview,
    FlattenNesting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RuleFamily {
    Structural,
    Bypass,
    Architecture,
}

#[derive(Debug, Clone, Copy)]
enum RuleScope {
    ProductionRust,
    CoreDomainRust,
}

pub(super) use detectors::crate_root_aliases;
pub(super) use filters::CrateRoots;

pub(super) fn rule_applies(
    rule: &RuleDef,
    workspace_path: &WorkspacePath,
    roots: CrateRoots<'_>,
) -> bool {
    filters::rule_applies(rule, workspace_path, roots)
}

pub(super) fn repair_hint(kind: RepairKind) -> RepairHint {
    match kind {
        RepairKind::None => RepairHint::none(),
        RepairKind::RemoveAllowAttribute => RepairHint::remove_allow_attribute("allow".to_owned()),
        RepairKind::ReplaceDependency => RepairHint::replace_dependency(
            "tokio/axum/sqlx/reqwest".to_owned(),
            "typed port".to_owned(),
        ),
        RepairKind::RequiresHumanReview => {
            RepairHint::requires_human_review("manual structural rewrite required".to_owned())
        }
        RepairKind::FlattenNesting => {
            RepairHint::flatten_nesting("flatten deeply nested control flow".to_owned())
        }
    }
}

pub(super) const RULES: &[RuleDef] = &[
    RuleDef {
        id: "BOUNDED_EXECUTION_UNBOUNDED_LOOP",
        family: RuleFamily::Structural,
        message: "BOUNDED_EXECUTION_UNBOUNDED_LOOP: unbounded retry requires a named bound with cited evidence",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_unbounded_loop),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR",
        family: RuleFamily::Structural,
        message: "BOUNDED_EXECUTION_UNBOUNDED_ITERATOR: unbounded iterator source requires a named bound with cited evidence",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_unbounded_iterator),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "FUNC_NESTING_DEPTH",
        family: RuleFamily::Structural,
        message: "FUNC_NESTING_DEPTH: flatten deeply nested control flow (max nesting depth > 2)",
        effect: FindingEffect::Reject,
        repair: RepairKind::FlattenNesting,
        detect: Detector::Engine(AstEngine::detect_nesting_depth),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "FUNC_RECURSION_DIRECT",
        family: RuleFamily::Structural,
        message: "FUNC_RECURSION_DIRECT: function calls itself by name; rewrite to iteration or bound recursion",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_recursion_direct),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "FUNC_PRINT_STDOUT",
        family: RuleFamily::Structural,
        message: "FUNC_PRINT_STDOUT: use typed output/reporting instead of print! or println!",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_print_stdout),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "FUNC_PRINT_STDERR",
        family: RuleFamily::Structural,
        message: "FUNC_PRINT_STDERR: use typed diagnostics instead of eprint! or eprintln!",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_print_stderr),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "FUNC_WILDCARD_IMPORT",
        family: RuleFamily::Structural,
        message: "FUNC_WILDCARD_IMPORT: replace wildcard imports with explicit imports",
        effect: FindingEffect::Informational,
        repair: RepairKind::None,
        detect: Detector::Engine(AstEngine::detect_wildcard_import),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "FUNC_UNWRAP_OR",
        family: RuleFamily::Structural,
        message: "FUNC_UNWRAP_OR: replace unwrap_or defaults with explicit typed recovery",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_unwrap_or),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "FUNC_RESULT_STRING",
        family: RuleFamily::Structural,
        message: "FUNC_RESULT_STRING: use typed error types instead of String for Result error variants",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_result_string),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "BYPASS_ALLOW_ATTR",
        family: RuleFamily::Bypass,
        message: "BYPASS_ALLOW_ATTR: remove item-level #[allow(...)] suppression",
        effect: FindingEffect::Reject,
        repair: RepairKind::RemoveAllowAttribute,
        detect: Detector::Engine(AstEngine::detect_allow_attr),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "BYPASS_EXPECT_ATTR",
        family: RuleFamily::Bypass,
        message: "BYPASS_EXPECT_ATTR: remove item-level #[expect(...)] suppression",
        effect: FindingEffect::Reject,
        repair: RepairKind::RemoveAllowAttribute,
        detect: Detector::Engine(AstEngine::detect_expect_attr),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "BYPASS_CFG_ATTR_ALLOW",
        family: RuleFamily::Bypass,
        message: "BYPASS_CFG_ATTR_ALLOW: remove cfg_attr allow(...) suppression",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_cfg_attr_allow),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "BYPASS_CRATE_ALLOW",
        family: RuleFamily::Bypass,
        message: "BYPASS_CRATE_ALLOW: remove crate-level #![allow(...)] suppression",
        effect: FindingEffect::Reject,
        repair: RepairKind::RemoveAllowAttribute,
        detect: Detector::Engine(AstEngine::detect_crate_allow),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "BYPASS_CRATE_EXPECT",
        family: RuleFamily::Bypass,
        message: "BYPASS_CRATE_EXPECT: remove crate-level #![expect(...)] suppression",
        effect: FindingEffect::Reject,
        repair: RepairKind::RemoveAllowAttribute,
        detect: Detector::Engine(AstEngine::detect_crate_expect),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "BYPASS_INLINE_SUPPRESSION",
        family: RuleFamily::Bypass,
        message: "BYPASS_INLINE_SUPPRESSION: remove ast-grep-ignore or sg-ignore inline suppression",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_inline_suppression),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "BYPASS_GENERATED_INCLUDE",
        family: RuleFamily::Bypass,
        message: "BYPASS_GENERATED_INCLUDE: do not include generated code through OUT_DIR",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::Engine(AstEngine::detect_generated_include),
        scope: RuleScope::ProductionRust,
    },
    RuleDef {
        id: "ARCHITECTURE_IMPORT_CORE_INFRA",
        family: RuleFamily::Architecture,
        message: "ARCHITECTURE_IMPORT_CORE_INFRA: core/domain code must not import infrastructure crates",
        effect: FindingEffect::Reject,
        repair: RepairKind::ReplaceDependency,
        detect: Detector::String(detectors::detect_core_infra_import_in_code),
        scope: RuleScope::CoreDomainRust,
    },
    RuleDef {
        id: "ARCHITECTURE_IMPORT_CORE_FS",
        family: RuleFamily::Architecture,
        message: "ARCHITECTURE_IMPORT_CORE_FS: core/domain code must use typed ports instead of direct filesystem, environment, or network I/O",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::String(detectors::detect_core_fs_import_in_code),
        scope: RuleScope::CoreDomainRust,
    },
    RuleDef {
        id: "ARCHITECTURE_IMPORT_CORE_TIME",
        family: RuleFamily::Architecture,
        message: "ARCHITECTURE_IMPORT_CORE_TIME: core/domain code must accept time through an injected clock port",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::String(detectors::detect_core_time_import_in_code),
        scope: RuleScope::CoreDomainRust,
    },
    RuleDef {
        id: "ARCHITECTURE_IMPORT_CORE_RANDOM",
        family: RuleFamily::Architecture,
        message: "ARCHITECTURE_IMPORT_CORE_RANDOM: core/domain code must accept entropy through an injected random source",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::String(detectors::detect_core_random_import_in_code),
        scope: RuleScope::CoreDomainRust,
    },
    RuleDef {
        id: "ARCHITECTURE_IMPORT_CORE_PROCESS",
        family: RuleFamily::Architecture,
        message: "ARCHITECTURE_IMPORT_CORE_PROCESS: core/domain code must delegate process spawning to the shell through a typed port",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::String(detectors::detect_core_process_import_in_code),
        scope: RuleScope::CoreDomainRust,
    },
    RuleDef {
        id: "ARCHITECTURE_EFFECT_CORE_ASYNC",
        family: RuleFamily::Architecture,
        message: "ARCHITECTURE_EFFECT_CORE_ASYNC: core/domain code must stay synchronous; async execution belongs to the shell",
        effect: FindingEffect::Reject,
        repair: RepairKind::ReplaceDependency,
        detect: Detector::String(detectors::detect_core_async_effect_in_code),
        scope: RuleScope::CoreDomainRust,
    },
    RuleDef {
        id: "ARCHITECTURE_EFFECT_CORE_STATE",
        family: RuleFamily::Architecture,
        message: "ARCHITECTURE_EFFECT_CORE_STATE: core/domain code must not use ambient mutable state; pass explicit values through typed ports",
        effect: FindingEffect::Reject,
        repair: RepairKind::RequiresHumanReview,
        detect: Detector::String(detectors::detect_core_state_effect_in_code),
        scope: RuleScope::CoreDomainRust,
    },
];
