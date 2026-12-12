use autospec_core::autonomous::waterfall::sha256_hex;
use serde_json::{json, Value};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "accountability/domain.rs"]
mod domain;
#[path = "accountability/github.rs"]
pub mod github;
#[path = "accountability/render.rs"]
mod render;
#[path = "accountability/store.rs"]
mod store;

#[allow(unused_imports)]
pub use store::{AccountabilityStatus, AccountabilityStore, RecoveryManifest, RecoveryState};

pub const ACCOUNTABILITY_SCHEMA: u64 = 1;

#[allow(unused_imports)]
pub use domain::*;
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderedProjection {
    pub revision: u64,
    pub digest: String,
    pub desired_high_watermark: u64,
    pub markdown: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectionDisposition {
    DegradableTransport,
    IntegrityBlock,
}

#[derive(Debug)]
pub struct AccountabilityError {
    message: String,
    projection_disposition: Option<ProjectionDisposition>,
    retry_after_seconds: Option<u64>,
}

impl AccountabilityError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            projection_disposition: None,
            retry_after_seconds: None,
        }
    }

    fn projection(message: impl Into<String>, disposition: ProjectionDisposition) -> Self {
        Self {
            message: message.into(),
            projection_disposition: Some(disposition),
            retry_after_seconds: None,
        }
    }

    pub fn projection_disposition(&self) -> Option<ProjectionDisposition> {
        self.projection_disposition
    }

    pub fn retry_after_seconds(&self) -> Option<u64> {
        self.retry_after_seconds
    }

    fn with_retry_after(mut self, retry_after_seconds: Option<u64>) -> Self {
        self.retry_after_seconds = retry_after_seconds;
        self
    }

    fn into_projection(mut self, disposition: ProjectionDisposition) -> Self {
        if self.projection_disposition.is_none() {
            self.projection_disposition = Some(disposition);
        }
        self
    }
}

impl fmt::Display for AccountabilityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for AccountabilityError {}

fn validate_summary(value: String, field: &str) -> Result<String, AccountabilityError> {
    let sanitized = sanitize_text(&value, 1024);
    if sanitized.trim().is_empty() {
        return Err(AccountabilityError::new(format!("{field} is mandatory")));
    }
    Ok(sanitized)
}

/// PEM (RFC 7468) boundary markers are `-----BEGIN <label>-----` or
/// `-----END <label>-----`. `sanitize_text` tokenizes on whitespace, so a
/// label containing spaces spans several tokens; the boundary is identified
/// structurally as the five-dash delimiter followed by the exact keyword at
/// token start, then token end or the space separating the label.
fn is_pem_boundary(lower: &str, keyword: &str) -> bool {
    let Some(rest) = lower.strip_prefix("-----") else {
        return false;
    };
    let Some(after) = rest.strip_prefix(keyword) else {
        return false;
    };
    after.is_empty() || after.starts_with(' ')
}

/// A token shape that identifies a credential, a local path, or a templating or
/// markup delimiter that must not survive into a rendered report.
///
/// This was a thirty-term `||` ladder over literal substring and prefix tests.
/// A ladder is the wrong shape for a list of shapes: every row is independent,
/// none depends on the row above it, and the only thing the ordering expressed
/// was the order someone happened to type them. Reading the verdict required
/// holding all thirty terms at once, and a new credential shape could be added
/// without anything indicating whether the others still matched. As a table each
/// row is one named shape with one predicate, which is the unit a reviewer can
/// check and the unit a test can enumerate — see
/// `sanitizer_redacts_every_credential_shape_in_the_table`, which covers every
/// row below.
///
/// What a table row tests. `Prefix` and `Exact` are the shapes that dominated the
/// old ladder; `Contains` covers the delimiters; the two path rows are structural
/// enough that a closure is clearer than another variant.
/// One row of the credential table.
///
/// Two fields, because the old ladder had two independent dimensions that it
/// conflated:
///
/// * `needle` — the literal to look for. Most shapes are prefix or whole-token
///   tests on that literal; a few are structural and carry no needle.
/// * `fold` — whether the comparison sees the token lower-cased or as authored.
///   The old ladder mixed these: `token.starts_with("ghp_")` on the raw token but
///   `lower.starts_with("xoxb-")` on a lower-cased copy, with nothing marking
///   which was which. Getting this wrong is invisible — a lower-cased vendor
///   prefix would also redact an ordinary word that happens to fold into it.
struct Shape {
    /// The literal to match, or `None` for a structural row that inspects the
    /// token rather than comparing it to a constant.
    needle: Option<&'static str>,
    /// How the token is presented to the comparison.
    fold: Fold,
    /// What kind of comparison `needle` (or the structural test) performs.
    test: Test,
}

/// Whether a shape's comparison sees the lower-cased token or the raw one.
#[derive(Copy, Clone)]
enum Fold {
    /// Compare against `token.to_ascii_lowercase()`. Case-insensitive: a
    /// `GLPAT-` prefix, a `Private` keyword.
    Lowercased,
    /// Compare against the token exactly as it appears. Case-sensitive: vendor
    /// token prefixes, which are case-sensitive by construction, and the path
    /// shapes, where lower-casing would change which paths match.
    AsAuthored,
}

/// What kind of comparison a row performs.
enum Test {
    /// The token begins with `needle`.
    Prefix,
    /// The token is exactly `needle`.
    Exact,
    /// The token contains `needle`.
    Contains,
    /// The token begins with `needle` and is at least this long. An AWS access
    /// key id: a bare prefix would redact ordinary words starting `AKIA`.
    PrefixedAtLeast(usize),
    /// The token contains every needle. The `private` + `key` conjunction, which
    /// is why it is a row of its own rather than two rows.
    ContainsAll(&'static [&'static str]),
    /// The text after `=` looks like a local path or a scheme. `key=value` pairs
    /// are how credentials reach this renderer, so the value is judged on its
    /// own: `token=/Users/...` redacts.
    AssignmentValueIsLocalPath,
    /// The token's second byte is `:` — what a Windows drive or `scheme:` looks
    /// like once the text has been split on whitespace.
    SecondByteIsColon,
}

impl Shape {
    /// Build a case-insensitive literal row.
    const fn contains(needle: &'static str) -> Self {
        Self {
            needle: Some(needle),
            fold: Fold::Lowercased,
            test: Test::Contains,
        }
    }

    /// Build a case-insensitive whole-token row.
    const fn exact(needle: &'static str) -> Self {
        Self {
            needle: Some(needle),
            fold: Fold::Lowercased,
            test: Test::Exact,
        }
    }

    /// Build a case-insensitive prefix row.
    const fn prefix(needle: &'static str) -> Self {
        Self {
            needle: Some(needle),
            fold: Fold::Lowercased,
            test: Test::Prefix,
        }
    }

    fn matches(&self, lower: &str, raw: &str) -> bool {
        let presented = match self.fold {
            Fold::Lowercased => lower,
            Fold::AsAuthored => raw,
        };
        match &self.test {
            Test::Prefix => self
                .needle
                .is_some_and(|needle| presented.starts_with(needle)),
            Test::Exact => self.needle.is_some_and(|needle| presented == needle),
            Test::Contains => self.needle.is_some_and(|needle| presented.contains(needle)),
            Test::PrefixedAtLeast(min) => self
                .needle
                .is_some_and(|needle| presented.starts_with(needle) && presented.len() >= *min),
            Test::ContainsAll(needles) => needles.iter().all(|needle| lower.contains(needle)),
            Test::AssignmentValueIsLocalPath => raw.split_once('=').is_some_and(|(_, value)| {
                value.starts_with('/')
                    || value.starts_with('~')
                    || value.starts_with("\\\\")
                    || value.as_bytes().get(1) == Some(&b':')
            }),
            Test::SecondByteIsColon => raw.as_bytes().get(1) == Some(&b':'),
        }
    }
}

/// Every credential shape `sanitize_text` redacts, one row each.
///
/// The order carries no meaning: the old ladder was a chain of `||`, so the first
/// matching term decided nothing the later terms would not also decide.
const SECRET_SHAPES: &[Shape] = &[
    // Vendor token prefixes. Case-sensitive: these are the literal prefixes the
    // vendors issue, and folding them would redact ordinary words that happen to
    // lower-case into one.
    Shape {
        needle: Some("ghp_"),
        fold: Fold::AsAuthored,
        test: Test::Prefix,
    },
    Shape {
        needle: Some("github_pat_"),
        fold: Fold::AsAuthored,
        test: Test::Prefix,
    },
    Shape {
        needle: Some("AKIA"),
        fold: Fold::AsAuthored,
        test: Test::PrefixedAtLeast(20),
    },
    // Vendor token prefixes that arrive in either case.
    Shape::prefix("xoxb-"),
    Shape::prefix("xoxp-"),
    Shape::prefix("glpat-"),
    Shape::prefix("sk-"),
    // Assignment-style credentials. A prefix test, not a whole-token one: the
    // needle already ends in `=`, and `GITHUB_TOKEN=secret` is the whole token
    // that has to match, so `exact` would never fire on anything but a bare
    // `token=`.
    Shape::prefix("github_token="),
    Shape::prefix("token="),
    Shape::prefix("password="),
    Shape::prefix("api_key="),
    Shape::prefix("apikey="),
    Shape::prefix("secret="),
    // The redaction keyword itself, and the pair that names a private key.
    Shape::exact("private"),
    Shape::exact("key"),
    Shape {
        needle: None,
        fold: Fold::Lowercased,
        test: Test::ContainsAll(&["private", "key"]),
    },
    // PEM boundary markers, `-----BEGIN <label>-----` / `-----END <label>-----`.
    Shape::contains("-----begin"),
    Shape::contains("-----end"),
    // Local paths and drive-letter schemes, read as authored: lower-casing a
    // path would not change a leading `/`, but it would change a `~C:` drive.
    Shape {
        needle: Some("/"),
        fold: Fold::AsAuthored,
        test: Test::Prefix,
    },
    Shape {
        needle: Some("~"),
        fold: Fold::AsAuthored,
        test: Test::Prefix,
    },
    Shape {
        needle: Some("\\\\"),
        fold: Fold::AsAuthored,
        test: Test::Prefix,
    },
    Shape {
        needle: None,
        fold: Fold::AsAuthored,
        test: Test::SecondByteIsColon,
    },
    Shape {
        needle: None,
        fold: Fold::AsAuthored,
        test: Test::AssignmentValueIsLocalPath,
    },
    // Assignment values that embed a path or scheme.
    Shape::contains("=/"),
    Shape::contains("=~/"),
    Shape::contains("=\\\\"),
    // Template expressions and markup delimiters, which can carry executable
    // content into a renderer that does not escape them.
    Shape::contains("%%{"),
    Shape::contains("<!--"),
    Shape::contains("-->"),
    Shape::contains("<script"),
];

/// The credential keyword whose presence means the NEXT token is also secret.
/// `Bearer <token>` puts the credential in the token after the scheme word, so
/// redacting only `bearer` would leave the credential itself in the report.
const SCHEME_THAT_REDACTS_NEXT: &str = "bearer";

fn sanitize_text(value: &str, limit: usize) -> String {
    let mut output = String::with_capacity(value.len().min(limit));
    let mut redact_next = false;
    let mut pem_block = false;
    for token in value.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        if is_pem_boundary(&lower, "begin") {
            pem_block = true;
        }
        // A token matches if any row does. Each row supplies its own case, so a
        // shape that must be compared as-authored is not folded into the
        // lower-cased comparison by accident.
        let secret = pem_block
            || redact_next
            || SECRET_SHAPES
                .iter()
                .any(|shape| shape.matches(&lower, token));
        let token = if secret { "[redacted]" } else { token };
        redact_next = lower == SCHEME_THAT_REDACTS_NEXT;
        for character in token.chars() {
            if output.len() + character.len_utf8() > limit {
                break;
            }
            if !character.is_control()
                && !matches!(
                    character,
                    '<' | '>' | '`' | '[' | ']' | '{' | '}' | '%' | '|'
                )
            {
                output.push(character);
            }
        }
        if output.len() < limit {
            output.push(' ');
        }
    }
    output.trim().to_owned()
}

fn object<'a>(
    value: &'a Value,
    name: &str,
) -> Result<&'a serde_json::Map<String, Value>, AccountabilityError> {
    value
        .as_object()
        .ok_or_else(|| AccountabilityError::new(format!("{name} must be an object")))
}

fn required<'a>(
    object: &'a serde_json::Map<String, Value>,
    field: &str,
) -> Result<&'a Value, AccountabilityError> {
    object
        .get(field)
        .ok_or_else(|| AccountabilityError::new(format!("missing {field}")))
}

fn string<'a>(
    object: &'a serde_json::Map<String, Value>,
    field: &str,
) -> Result<&'a str, AccountabilityError> {
    required(object, field)?
        .as_str()
        .ok_or_else(|| AccountabilityError::new(format!("{field} must be a string")))
}

fn unsigned(
    object: &serde_json::Map<String, Value>,
    field: &str,
) -> Result<u64, AccountabilityError> {
    required(object, field)?
        .as_u64()
        .ok_or_else(|| AccountabilityError::new(format!("{field} must be an unsigned integer")))
}

fn timestamp_now() -> Result<u64, AccountabilityError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| AccountabilityError::new("system clock precedes Unix epoch"))
}
