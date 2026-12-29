//! REST calls through the real `gh`, which owns authentication and the proxy settings.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use super::{fail, launcher, CommandFailure, Outcome};

pub(super) const PAGE: usize = 100;

pub(super) struct Api {
    gh: PathBuf,
}

/// A failed request. `status` is the HTTP status when GitHub answered.
#[derive(Debug)]
pub(super) struct ApiError {
    pub message: String,
    pub status: Option<u16>,
}

impl From<ApiError> for CommandFailure {
    fn from(error: ApiError) -> Self {
        CommandFailure::status(error.message, 1)
    }
}

fn http_status(stderr: &str) -> Option<u16> {
    let (_, tail) = stderr.rsplit_once("(HTTP ")?;
    tail.split_once(')')?.0.parse().ok()
}

/// Percent-encode one path segment or query value.
pub(super) fn encode(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

impl Api {
    /// The first `gh` on `PATH` that is not our own launcher.
    pub(super) fn from_path() -> Outcome<Self> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let found = std::env::split_paths(&path)
            .map(|dir| dir.join("gh"))
            .find(|candidate| candidate.is_file() && !launcher::is_launcher(candidate));
        match found {
            Some(gh) => Ok(Self { gh }),
            None => Err(CommandFailure::status(
                "gh-rest: no real gh found on PATH",
                127,
            )),
        }
    }

    pub(super) fn pass_through(&self, args: &[String]) -> Outcome {
        let status = Command::new(&self.gh)
            .args(args)
            .status()
            .map_err(|error| CommandFailure::status(format!("cannot run gh: {error}"), 127))?;
        match status.code() {
            Some(0) => Ok(()),
            code => Err(CommandFailure::status(String::new(), code.unwrap_or(1))),
        }
    }

    fn request(&self, args: &[&str], body: Option<&Value>) -> Result<String, ApiError> {
        let output = run(&self.gh, args, body).map_err(|error| ApiError {
            message: format!("cannot run gh api: {error}"),
            status: None,
        })?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(ApiError {
            status: http_status(&stderr),
            message: stderr,
        })
    }

    pub(super) fn text(&self, path: &str, accept: &str) -> Result<String, ApiError> {
        self.request(&["api", "-H", &format!("Accept: {accept}"), path], None)
    }

    pub(super) fn get(&self, path: &str) -> Result<Value, ApiError> {
        parse(&self.request(&["api", path], None)?)
    }

    pub(super) fn send(&self, method: &str, path: &str, body: &Value) -> Result<Value, ApiError> {
        parse(&self.request(&["api", "-X", method, path, "--input", "-"], Some(body))?)
    }

    pub(super) fn delete(&self, path: &str) -> Result<(), ApiError> {
        self.request(&["api", "-X", "DELETE", path], None).map(drop)
    }

    /// Up to `limit` entries that pass `keep`, reading page after page. `key` names the array in
    /// answers that wrap it in an object.
    pub(super) fn pages(
        &self,
        path: &str,
        key: Option<&str>,
        limit: usize,
        keep: impl Fn(&Value) -> bool,
    ) -> Result<Vec<Value>, ApiError> {
        let joint = if path.contains('?') { '&' } else { '?' };
        let mut found = Vec::new();
        for page in 1.. {
            let mut answer = self.get(&format!("{path}{joint}per_page={PAGE}&page={page}"))?;
            let list = match key {
                Some(key) => answer[key].take(),
                None => answer,
            };
            let Value::Array(entries) = list else {
                return Err(ApiError {
                    message: format!("gh api {path}: the answer is not a list"),
                    status: None,
                });
            };
            let last = entries.len() < PAGE;
            found.extend(entries.into_iter().filter(&keep));
            if last || found.len() >= limit {
                break;
            }
        }
        found.truncate(limit);
        Ok(found)
    }
}

fn run(gh: &Path, args: &[&str], body: Option<&Value>) -> std::io::Result<std::process::Output> {
    let mut child = Command::new(gh)
        .args(args)
        .stdin(if body.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let (Some(body), Some(mut stdin)) = (body, child.stdin.take()) {
        stdin.write_all(body.to_string().as_bytes())?;
    }
    child.wait_with_output()
}

fn parse(text: &str) -> Result<Value, ApiError> {
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(text).map_err(|error| ApiError {
        message: format!("gh api returned something that is not JSON: {error}"),
        status: None,
    })
}

/// Read a value that must be a string, such as `html_url` of a created object.
pub(super) fn string(value: &Value, key: &str) -> Outcome<String> {
    match value[key].as_str() {
        Some(text) => Ok(text.to_owned()),
        None => fail(format!("gh api: the answer has no {key}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_status_gh_prints() {
        assert_eq!(http_status("gh: Not Found (HTTP 404)"), Some(404));
        assert_eq!(http_status("dial tcp: timeout"), None);
    }

    #[test]
    fn encodes_labels_and_branches() {
        assert_eq!(encode("good first/issue+1"), "good%20first%2Fissue%2B1");
    }
}
