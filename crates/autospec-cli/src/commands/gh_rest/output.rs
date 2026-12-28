//! `--json` and `--jq` output, shaped like that of `gh`.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Map, Value};

use super::args::Parsed;
use super::{fail, CommandFailure, Outcome};

/// Build one object with the requested fields. `field` answers `None` for a name it does not know.
pub(super) fn select(
    names: &[String],
    mut field: impl FnMut(&str) -> Outcome<Option<Value>>,
) -> Outcome<Value> {
    let mut object = Map::new();
    for name in names {
        let Some(value) = field(name)? else {
            return fail(format!("Unknown JSON field: \"{name}\" (gh-rest)"));
        };
        object.insert(name.clone(), value);
    }
    Ok(Value::Object(object))
}

/// Print text. A reader that stops early (`gh pr diff 7 | head`) ends the command quietly with the
/// exit code of a closed pipe; any other failure is an error, so a cut-off file is never a success.
pub(super) fn write(text: &str) -> Outcome {
    const CLOSED_PIPE: i32 = 141;
    let mut stdout = std::io::stdout().lock();
    let written = stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush());
    written.map_err(|error| match error.kind() {
        std::io::ErrorKind::BrokenPipe => CommandFailure::status(String::new(), CLOSED_PIPE),
        _ => CommandFailure::status(format!("cannot write the output: {error}"), 1),
    })
}

pub(super) fn emit(value: &Value, parsed: &Parsed) -> Outcome {
    match parsed.value("jq") {
        Some(expression) => filter(value, expression),
        None => {
            say!("{value}");
            Ok(())
        }
    }
}

/// `gh` prints raw strings and an empty line for null; `jq -r` would print the word "null".
fn filter(value: &Value, expression: &str) -> Outcome {
    let program = format!("({expression}\n) | if . == null then \"\" else . end");
    let unavailable = |error| CommandFailure::status(format!("cannot run jq: {error}"), 1);
    let mut child = Command::new("jq")
        .args(["-rc", &program])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(unavailable)?;
    if let Some(mut stdin) = child.stdin.take() {
        // A filter such as `empty` may stop reading early; its exit status is what counts.
        let _ = stdin.write_all(value.to_string().as_bytes());
    }
    let status = child.wait().map_err(unavailable)?;
    if status.success() {
        return Ok(());
    }
    fail(format!(
        "failed to evaluate the jq expression: {expression}"
    ))
}
