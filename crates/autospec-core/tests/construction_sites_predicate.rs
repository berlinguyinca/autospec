//! Characterization tests for `construction_sites::predicate_platforms`.
//!
//! Written against the original implementation and confirmed green *before*
//! the REPEATED_STRUCTURE refactor, so the refactor can be shown to preserve
//! behaviour. Three of the cases below record quirks rather than intent, and
//! say so.

use autospec_core::construction_sites::predicate_platforms;
use autospec_core::platform_gate::Platform;

/// Every platform, in the order the existing table in `construction_sites.rs`
/// tests expects. Used to spell out "everything except ...".
const ALL: [Platform; 4] = [
    Platform::Linux,
    Platform::Macos,
    Platform::Windows,
    Platform::FreeBSD,
];

fn only(p: Platform) -> Vec<Platform> {
    vec![p]
}

fn classify(inner: &str) -> Option<Vec<Platform>> {
    predicate_platforms(inner)
}

// --- simple terms ----------------------------------------------------------

#[test]
fn a_simple_platform_term_classifies_to_itself() {
    assert_eq!(classify("windows"), Some(only(Platform::Windows)));
    assert_eq!(
        classify("unix"),
        Some(vec![Platform::Linux, Platform::Macos, Platform::FreeBSD])
    );
}

/// QUIRK, not intent: bare `linux`, `macos` and `freebsd` are *not* platform
/// terms. `parse_simple` knows exactly two shorthands — `unix` and `windows`
/// — plus the `key = "value"` forms. So `cfg(linux)` classifies to nothing,
/// while `cfg(target_os = "linux")` does.
///
/// This is not my inference; it is what the original function returns, and it
/// is the kind of thing that reads like a bug but is out of scope here.
#[test]
fn only_unix_and_windows_have_shorthands() {
    for bare in ["linux", "macos", "freebsd"] {
        assert_eq!(
            classify(bare),
            None,
            "{bare} has no shorthand and must not classify"
        );
    }
    assert_eq!(
        classify("target_os = \"linux\""),
        Some(only(Platform::Linux))
    );
    assert_eq!(classify("target_family = \"unix\""), classify("unix"));
    assert_eq!(
        classify("target_family = \"windows\""),
        Some(only(Platform::Windows))
    );
}

#[test]
fn the_uni_group_classifies_to_the_three_unices() {
    assert_eq!(
        classify("unix"),
        Some(vec![Platform::Linux, Platform::Macos, Platform::FreeBSD])
    );
}

#[test]
fn a_target_os_term_classifies_like_the_shorthand() {
    assert_eq!(
        classify("target_os = \"windows\""),
        classify("windows"),
        "the long form and the shorthand must agree"
    );
}

#[test]
fn surrounding_whitespace_is_trimmed() {
    assert_eq!(classify("  windows  "), classify("windows"));
    assert_eq!(classify("any( windows )"), classify("windows"));
}

/// The trim happens before the composition is recognised, so a padded
/// `all(...)` still parses as a composition rather than falling through to
/// `parse_platform_predicate` and returning `None`. Without this, dropping the
/// `trim` was invisible: every padded case above still reached the right arm
/// by accident.
#[test]
fn padding_does_not_hide_a_composition() {
    for padded in [
        " any(unix, windows) ",
        "\tall(unix, windows)\t",
        "\n  not(windows)\n  ",
    ] {
        assert_eq!(
            classify(padded),
            classify(padded.trim()),
            "{padded:?} must classify the same as its trimmed form"
        );
    }
    // And each really is a composition, not a fallthrough to None.
    assert_eq!(classify(" all(unix, windows) "), Some(vec![]));
    assert_eq!(
        classify("  not(windows)  "),
        Some(vec![Platform::Linux, Platform::Macos, Platform::FreeBSD])
    );
}

// --- any / all / not -------------------------------------------------------

#[test]
fn any_is_the_union() {
    assert_eq!(
        classify("any(target_os = \"macos\", target_os = \"freebsd\")"),
        Some(vec![Platform::Macos, Platform::FreeBSD])
    );
    // A union absorbs duplicates rather than listing them twice.
    assert_eq!(
        classify("any(windows, windows)"),
        Some(only(Platform::Windows)),
        "the result is a set"
    );
}

#[test]
fn all_is_the_intersection() {
    // `windows` and `unix` overlap on nothing, so the intersection is empty.
    assert_eq!(
        classify("all(windows, unix)"),
        Some(vec![]),
        "an empty intersection is still a decided set, not None"
    );
    assert_eq!(
        classify("all(unix, target_os = \"macos\")"),
        Some(only(Platform::Macos)),
        "macos is the only platform both admit"
    );
    // Intersection is order-independent.
    assert_eq!(
        classify("all(target_os = \"macos\", unix)"),
        classify("all(unix, target_os = \"macos\")")
    );
}

#[test]
fn not_is_the_complement() {
    assert_eq!(
        classify("not(target_os = \"macos\")"),
        Some(vec![Platform::Linux, Platform::Windows, Platform::FreeBSD])
    );
    assert_eq!(
        classify("not(any(target_os = \"macos\", windows))"),
        Some(vec![Platform::Linux, Platform::FreeBSD])
    );
    // Double negation returns to where it started.
    assert_eq!(
        classify("not(not(windows))"),
        Some(only(Platform::Windows)),
        "a double negation is the original set"
    );
    assert_eq!(
        classify("not(windows)"),
        Some(vec![Platform::Linux, Platform::Macos, Platform::FreeBSD])
    );
}

// --- composition -----------------------------------------------------------

#[test]
fn compositions_nest() {
    // all(test, any(macos, freebsd)) — `test` is platform-neutral and skipped,
    // so the scope is the union.
    assert_eq!(
        classify("all(test, any(target_os = \"macos\", target_os = \"freebsd\"))"),
        Some(vec![Platform::Macos, Platform::FreeBSD])
    );
    assert_eq!(
        classify("any(all(windows, unix), windows)"),
        Some(only(Platform::Windows)),
        "all(windows, unix) is empty, and the union with windows is windows"
    );
}

#[test]
fn a_platform_neutral_term_does_not_restrict_the_set() {
    // `any` skips a neutral term entirely rather than contributing "everything".
    assert_eq!(
        classify("any(windows, test)"),
        Some(only(Platform::Windows)),
        "`test` must be skipped, not unioned in as the full set"
    );
    assert_eq!(
        classify("all(windows, test)"),
        Some(only(Platform::Windows)),
        "`test` must be skipped, not intersected in"
    );
    assert_eq!(
        classify("not(all(test))"),
        None,
        "all(test) classifies to nothing, so there is nothing to complement"
    );
}

// --- the None cases --------------------------------------------------------

/// A composition with no platform term determines no platform set. This is
/// what makes a pure feature or mode gate a non-restriction.
#[test]
fn a_composition_with_no_platform_term_is_not_a_platform_restriction() {
    for inner in [
        "feature = \"serde\"",
        "test",
        "target_arch = \"x86_64\"",
        "",
        "any(feature = \"a\", feature = \"b\")",
        "all(feature = \"a\")",
        "not(test)",
        "not(feature = \"a\")",
    ] {
        assert_eq!(
            classify(inner),
            None,
            "{inner:?} must not classify to a platform set"
        );
    }
}

/// QUIRK, not intent: an *empty* composition also returns `None`, by the same
/// route — no term classified, so no set was determined. `any()` and `all()`
/// are not a full set and not an empty set; they are undecided.
#[test]
fn an_empty_composition_determines_no_set() {
    for inner in [
        "any()",
        "all()",
        "not()",
        "any(all())",
        "all(any())",
        "any(any())",
        "all(all())",
    ] {
        assert_eq!(
            classify(inner),
            None,
            "{inner:?} has no platform term, so it determines no set"
        );
    }
}

/// `not` propagates None with `?`, so a `not` of an undecided predicate is
/// undecided too — it does not become the full set.
#[test]
fn not_of_an_undecided_predicate_is_undecided() {
    assert_eq!(classify("not(test)"), None);
    assert_eq!(classify("not(any(feature = \"a\"))"), None);
    assert_eq!(classify("not(not(test))"), None);
}

/// QUIRK, not intent: a trailing comma is tolerated by the term splitter, so
/// `any(a,)` behaves as `any(a)`.
#[test]
fn a_trailing_comma_is_tolerated() {
    assert_eq!(
        classify("any(target_os = \"macos\",)"),
        Some(only(Platform::Macos))
    );
}
