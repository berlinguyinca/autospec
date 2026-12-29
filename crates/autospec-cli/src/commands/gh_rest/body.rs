//! `--body` and `--body-file`.

use std::io::Read;

use super::args::Parsed;
use super::{fail, Outcome};

pub(super) fn body(parsed: &Parsed) -> Outcome<Option<String>> {
    let Some(file) = parsed.value("body-file") else {
        return Ok(parsed.value("body").map(str::to_owned));
    };
    if parsed.value("body").is_some() {
        return fail("specify only one of `--body` or `--body-file`");
    }
    let mut text = String::new();
    let read = if file == "-" {
        std::io::stdin().read_to_string(&mut text).map(drop)
    } else {
        std::fs::read_to_string(file).map(|content| text = content)
    };
    match read {
        Ok(()) => Ok(Some(text)),
        Err(error) => fail(format!("cannot read {file}: {error}")),
    }
}
