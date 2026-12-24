//! `autospec protocol check` — validate a protocol envelope against the
//! compiled v1 schemas (issue #4795).
//!
//! The v1 protocol validator (`autospec_core::protocol`) fails closed: every
//! schema in `schemas/` compiles to a [`SchemaSet`], and a message is checked
//! against the schema its `schema` field names. This command is the first
//! non-test consumer of that library: it gives operators and CI a single
//! command to validate a message file, exiting 0 when the message conforms
//! and 2 with a machine-readable violation list when it does not.
//!
//! The command accepts one positional argument: the path to a JSON file
//! holding a single protocol envelope, a map of entity -> records, or a list
//! of named cases each with an `entity` and a `record` (the golden-fixture
//! shapes in `tests/fixtures/protocol/`). Each record is checked against the
//! schema its own `schema` field names.

use std::fs;
use std::path::{Path, PathBuf};

use autospec_core::protocol::negotiate::check_envelope;
use autospec_core::protocol::schema_ir::load_dir;
use autospec_core::protocol::ProtocolError;
use serde_json::Value;

/// Exit codes for this command (spec: exit 0 = valid, exit 2 = violation).
const EXIT_VALID: i32 = 0;
const EXIT_VIOLATION: i32 = 2;

/// Run `autospec protocol check <envelope.json>`.
///
/// Registered with the `status_code` command shape: `Ok(0)` exits 0, and a
/// non-zero code (or a usage error) becomes `CommandFailure::status`, so the
/// process exits with the violation code while the violation list goes to
/// stderr.
pub fn run(args: &[String]) -> Result<i32, String> {
    match args.first().map(String::as_str) {
        None | Some("--help") | Some("-h") => {
            print_usage();
            Ok(EXIT_VALID)
        }
        Some("check") => check(&args[1..]),
        Some(unknown) => Err(format!("unknown autospec protocol subcommand: {unknown}")),
    }
}

fn print_usage() {
    println!(
        "\
autospec protocol

USAGE:
    autospec protocol check <envelope.json>

Validate a protocol envelope against the compiled v1 schemas.

The envelope's `schema` field determines which schema validates it. The
command exits 0 when the message conforms and 2 with a machine-readable
violation list when it does not.

EXIT CODES:
    0    envelope conforms to the schema
    2    envelope violates the schema or cannot be read
"
    );
}

fn check(args: &[String]) -> Result<i32, String> {
    if args.len() != 1 {
        return Err("usage: autospec protocol check <envelope.json>".to_string());
    }
    let path = Path::new(&args[0]);
    let text =
        fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| format!("{} is not valid JSON: {e}", path.display()))?;

    // The schemas directory must load before anything is judged: a broken
    // schema layout is a diagnostic, not a silent pass (fail closed).
    let schemas_dir = schemas_dir()?;
    let schema_set = load_dir(&schemas_dir)
        .map_err(|e: ProtocolError| format!("cannot load protocol schemas: {e}"))?;

    // A file may carry a single envelope or a map of entity -> records (the
    // golden-fixture shape). Both are checked against the schema the record's
    // own `schema` field names.
    let mut checked = 0usize;
    let mut failed = false;
    if let Some(array) = value.as_array() {
        // The invalid-fixture shape: a list of named cases, each with an
        // `entity` and a `record`.
        for (index, case) in array.iter().enumerate() {
            let pointer = format!("$/{index}");
            let Some(record) = case.get("record") else {
                eprintln!("case at {pointer} carries no `record`");
                failed = true;
                continue;
            };
            checked += 1;
            if check_record(&schema_set, record, &pointer) {
                failed = true;
            }
        }
    } else if let Some(object) = value.as_object() {
        if object.contains_key("schema") {
            checked += 1;
            if check_record(&schema_set, &value, "$") {
                failed = true;
            }
        } else {
            for (entity, records) in object {
                match records {
                    Value::Array(records) => {
                        for (index, record) in records.iter().enumerate() {
                            let pointer = format!("$/{entity}/{index}");
                            checked += 1;
                            if check_record(&schema_set, record, &pointer) {
                                failed = true;
                            }
                        }
                    }
                    record => {
                        let pointer = format!("$/{entity}");
                        checked += 1;
                        if check_record(&schema_set, record, &pointer) {
                            failed = true;
                        }
                    }
                }
            }
        }
    } else {
        return Err(format!("{} must be a JSON object", path.display()));
    }
    if checked == 0 {
        return Err(format!("{} carries no records to check", path.display()));
    }
    if failed {
        return Ok(EXIT_VIOLATION);
    }
    println!("{checked} record(s) conform to the v1 protocol.");
    Ok(EXIT_VALID)
}

/// Validate one record and its envelope. Returns true when the record
/// failed validation (violations printed to stderr), false when it passed.
/// A record with no `schema` field fails.
fn check_record(
    schema_set: &autospec_core::protocol::schema_ir::SchemaSet,
    record: &Value,
    pointer: &str,
) -> bool {
    let Some(schema_name) = record.get("schema").and_then(Value::as_str) else {
        eprintln!(
            "record at {pointer} carries no `schema` field naming its entity (e.g. autospec.protocol.event.v1)"
        );
        return true;
    };
    let Some(entity) = schema_name
        .strip_prefix("autospec.protocol.")
        .and_then(|rest| rest.strip_suffix(".v1"))
    else {
        eprintln!(
            "schema `{schema_name}` at {pointer} does not name a v1 entity (expected autospec.protocol.<entity>.v1)"
        );
        return true;
    };
    let violations = schema_set.validate(entity, record);
    if !violations.is_empty() {
        eprintln!("Schema violations for {schema_name} at {pointer}:");
        for violation in &violations {
            eprintln!("  {}: {}", violation.pointer, violation.rule);
        }
        return true;
    }
    if let Err(e) = check_envelope(record, UNDERSTOOD_EXTENSIONS) {
        eprintln!("Envelope check failed for {schema_name} at {pointer}: {e}");
        return true;
    }
    false
}

/// Extensions this reader implements. Empty today: no v1 message may require
/// an extension this build has not implemented, which is the fail-closed
/// contract of `check_envelope`.
const UNDERSTOOD_EXTENSIONS: &[&str] = &[];

/// Locate the `schemas/` directory.
///
/// Resolution order, each candidate verified to hold a protocol schema:
/// 1. `$AUTOSPEC_PROTOCOL_SCHEMAS` when set (operator override);
/// 2. walking up from the current directory looking for `schemas/` that
///    contains `autospec-protocol-envelope.v1.schema.json` — this works both
///    from a source checkout and from an installed binary sitting next to a
///    deployment's schemas;
/// 3. walking up from the executable's own directory (the
///    `target/<profile>/autospec` layout of a workspace build).
///
/// Returns an error instead of panicking: a broken layout is a diagnostic,
/// not a crash.
fn schemas_dir() -> Result<PathBuf, String> {
    if let Some(override_dir) = std::env::var_os("AUTOSPEC_PROTOCOL_SCHEMAS") {
        let dir = PathBuf::from(override_dir);
        if let Some(root) = schema_root(&dir) {
            return Ok(root);
        }
        return Err(format!(
            "AUTOSPEC_PROTOCOL_SCHEMAS does not hold protocol schemas: {}",
            dir.display()
        ));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = std::env::current_dir() {
        candidates.push(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        candidates.push(exe);
    }
    find_schemas(&candidates).ok_or_else(|| {
        "cannot locate the protocol schemas directory (set AUTOSPEC_PROTOCOL_SCHEMAS)".to_string()
    })
}

fn find_schemas(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates
        .iter()
        .flat_map(|start| start.ancestors())
        .find_map(schema_root)
}

fn schema_root(dir: &Path) -> Option<PathBuf> {
    [dir.to_path_buf(), dir.join("schemas")]
        .into_iter()
        .find(|root| {
            root.join("autospec-protocol-envelope.v1.schema.json")
                .is_file()
        })
}

#[cfg(test)]
#[test]
fn schema_search_continues_after_exhausting_the_first_path() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas")
        .canonicalize()
        .expect("repository schemas");
    let candidates = [
        root.ancestors()
            .last()
            .unwrap()
            .join("missing-protocol-location"),
        root.parent().unwrap().join("target/debug/autospec"),
    ];
    assert_eq!(find_schemas(&candidates), Some(root.clone()));
    assert_eq!(schema_root(&root), Some(root));
}
