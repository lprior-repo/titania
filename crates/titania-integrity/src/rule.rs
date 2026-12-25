#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rule {
    ProtectedFile,
    ManifestWeakened,
    BuildCode,
    SpecialFile,
    ExistingTestChanged,
    TestDataChanged,
    TestIgnored,
    TestEmpty,
    TestTautology,
    TestExit,
    AssertShadowed,
    ProofEscape,
    ContractChanged,
    HardcodedAnswer,
    HiddenCfg,
    UncheckedTarget,
    HiddenSource,
    HiddenText,
    TestDetection,
    Suppression,
    TestVanished,
    SourceMutated,
    BaseUnusable,
}

impl Rule {
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::ProtectedFile => "INTEGRITY_PROTECTED_FILE",
            Self::ManifestWeakened => "INTEGRITY_MANIFEST_WEAKENED",
            Self::BuildCode => "INTEGRITY_BUILD_CODE",
            Self::SpecialFile => "INTEGRITY_SPECIAL_FILE",
            Self::ExistingTestChanged => "INTEGRITY_EXISTING_TEST_CHANGED",
            Self::TestDataChanged => "INTEGRITY_TEST_DATA_CHANGED",
            Self::TestIgnored => "INTEGRITY_TEST_IGNORED",
            Self::TestEmpty => "INTEGRITY_TEST_EMPTY",
            Self::TestTautology => "INTEGRITY_TEST_TAUTOLOGY",
            Self::TestExit => "INTEGRITY_TEST_EXIT",
            Self::AssertShadowed => "INTEGRITY_ASSERT_SHADOWED",
            Self::ProofEscape => "INTEGRITY_PROOF_ESCAPE",
            Self::ContractChanged => "INTEGRITY_CONTRACT_CHANGED",
            Self::HardcodedAnswer => "INTEGRITY_HARDCODED_ANSWER",
            Self::HiddenCfg => "INTEGRITY_HIDDEN_CFG",
            Self::UncheckedTarget => "INTEGRITY_UNCHECKED_TARGET",
            Self::HiddenSource => "INTEGRITY_HIDDEN_SOURCE",
            Self::HiddenText => "INTEGRITY_HIDDEN_TEXT",
            Self::TestDetection => "INTEGRITY_TEST_DETECTION",
            Self::Suppression => "INTEGRITY_SUPPRESSION",
            Self::TestVanished => "INTEGRITY_TEST_VANISHED",
            Self::SourceMutated => "INTEGRITY_SOURCE_MUTATED",
            Self::BaseUnusable => "INTEGRITY_BASE_UNUSABLE",
        }
    }

    #[must_use]
    pub const fn is_informational(self) -> bool {
        matches!(self, Self::UncheckedTarget)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub rule: Rule,
    pub path: String,
    pub line: u32,
    pub message: String,
}

impl Violation {
    #[must_use]
    pub fn new(rule: Rule, path: &str, line: u32, message: impl Into<String>) -> Self {
        Self { rule, path: path.to_owned(), line, message: message.into() }
    }
}
