use super::{Events, Level, RULES};
use hd_diag::Code;

const EXPECTED: [(&str, Code, Level, Option<Events>); 17] = [
    ("broken-doc-link", Code::BrokenDocLink, Level::Warn, None),
    (
        "dbg-in-dependency",
        Code::DbgInDependency,
        Level::Warn,
        Some(Events::FETCHED_DEBUG),
    ),
    (
        "derivation-line-drift",
        Code::DerivationLineDrift,
        Level::Warn,
        Some(Events::DERIVATIONS),
    ),
    (
        "lifetime-order",
        Code::LifetimeOrder,
        Level::Warn,
        Some(Events::MODULE),
    ),
    (
        "lost-write",
        Code::LostWrite,
        Level::Warn,
        Some(Events::PARAMETER_WRITE),
    ),
    (
        "map-get-store-back",
        Code::MapGetStoreBack,
        Level::Warn,
        Some(Events::MAP_STORE),
    ),
    (
        "mixed-script-identifier",
        Code::MixedScriptIdentifier,
        Level::Warn,
        Some(Events::IDENT),
    ),
    (
        "private-main",
        Code::PrivateMain,
        Level::Warn,
        Some(Events::MAIN_SITE),
    ),
    (
        "redundant-let-mut",
        Code::RedundantLetMut,
        Level::Warn,
        Some(Events::BINDING),
    ),
    (
        "unreachable-code",
        Code::UnreachableCode,
        Level::Warn,
        Some(Events::STATEMENT),
    ),
    (
        "unselected-main",
        Code::UnselectedMain,
        Level::Warn,
        Some(Events::MAIN_SITE),
    ),
    (
        "unsigned-comparison-always",
        Code::UnsignedComparisonAlways,
        Level::Warn,
        Some(Events::COMPARISON),
    ),
    (
        "unbound-disposable",
        Code::UnboundDisposable,
        Level::Deny,
        Some(Events::BINDING.union(Events::DISCARD)),
    ),
    (
        "unused-debug-text",
        Code::UnusedDebugText,
        Level::Warn,
        Some(Events::DISCARD),
    ),
    (
        "unused-derivation-fact",
        Code::UnusedDerivationFact,
        Level::Warn,
        Some(Events::DERIVATIONS),
    ),
    (
        "unused-local-binding",
        Code::UnusedLocalBinding,
        Level::Warn,
        Some(Events::BINDING),
    ),
    (
        "variant-binding-name-mismatch",
        Code::VariantBindingNameMismatch,
        Level::Warn,
        Some(Events::PATTERN),
    ),
];

#[test]
fn registry_is_the_exact_unique_rule_surface() {
    assert_eq!(RULES.len(), EXPECTED.len());
    for (rule, (name, code, default, events)) in RULES.iter().zip(EXPECTED) {
        assert_eq!(rule.name(), name);
        assert_eq!(rule.code(), code);
        assert_eq!(rule.default, default);
        assert_eq!(rule.events, events);
    }
    for (i, rule) in RULES.iter().enumerate() {
        assert!(
            RULES[..i]
                .iter()
                .all(|earlier| earlier.name() != rule.name() && earlier.code() != rule.code()),
            "duplicate registry entry for {}",
            rule.name()
        );
    }
}
