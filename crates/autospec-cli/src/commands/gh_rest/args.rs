//! Flag parsing for the translated commands.

use super::{fail, Outcome};

/// Flags one command accepts, written `long` or `long|s`.
pub(super) struct Spec {
    pub values: &'static [&'static str],
    pub switches: &'static [&'static str],
}

#[derive(Debug, Default)]
pub(super) struct Parsed {
    pub positional: Vec<String>,
    values: Vec<(&'static str, String)>,
    switches: Vec<&'static str>,
}

fn find(
    names: &'static [&'static str],
    long: Option<&str>,
    short: Option<char>,
) -> Option<&'static str> {
    names.iter().find_map(|name| {
        let (full, letter) = name.split_once('|').unwrap_or((name, ""));
        let hit = long == Some(full) || (short.is_some() && letter.chars().next() == short);
        hit.then_some(full)
    })
}

/// Split `--name=value`, `-nvalue` and `--name` into name and attached value.
fn split_flag(word: &str) -> (Option<&str>, Option<char>, Option<&str>) {
    if let Some(long) = word.strip_prefix("--") {
        return match long.split_once('=') {
            Some((name, value)) => (Some(name), None, Some(value)),
            None => (Some(long), None, None),
        };
    }
    let mut letters = word[1..].chars();
    let short = letters.next();
    let attached = letters.as_str();
    let attached = attached.strip_prefix('=').unwrap_or(attached);
    (None, short, (!attached.is_empty()).then_some(attached))
}

impl Parsed {
    pub(super) fn parse(args: &[String], spec: &Spec) -> Outcome<Self> {
        let mut parsed = Self::default();
        let mut words = args.iter();
        while let Some(word) = words.next() {
            if word == "--" {
                parsed.positional.extend(words.cloned());
                break;
            }
            if !word.starts_with('-') || word == "-" {
                parsed.positional.push(word.clone());
                continue;
            }
            let (long, short, attached) = split_flag(word);
            if let Some(name) = find(spec.values, long, short) {
                let Some(value) = attached
                    .map(str::to_owned)
                    .or_else(|| words.next().cloned())
                else {
                    return fail(format!("flag needs an argument: {word}"));
                };
                parsed.values.push((name, value));
            } else if let (Some(name), None | Some("true")) =
                (find(spec.switches, long, short), attached)
            {
                parsed.switches.push(name);
            } else {
                return fail(format!(
                    "gh-rest: flag {word} is not supported over the REST API; nothing was sent"
                ));
            }
        }
        Ok(parsed)
    }

    pub(super) fn value(&self, name: &str) -> Option<&str> {
        let mut hits = self.values.iter().rev();
        hits.find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Every value of a repeatable, comma-separated flag.
    pub(super) fn list(&self, name: &str) -> Vec<String> {
        self.values
            .iter()
            .filter(|(key, _)| *key == name)
            .flat_map(|(_, value)| value.split(','))
            .map(|item| item.trim().to_owned())
            .filter(|item| !item.is_empty())
            .collect()
    }

    pub(super) fn switch(&self, name: &str) -> bool {
        self.switches.contains(&name)
    }

    pub(super) fn limit(&self) -> Outcome<usize> {
        match self.value("limit").map(str::parse::<usize>) {
            None => Ok(30),
            Some(Ok(limit)) if limit > 0 => Ok(limit),
            Some(_) => fail("invalid value for --limit: must be a positive number"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: Spec = Spec {
        values: &["label|l", "limit|L", "body|b"],
        switches: &["draft|d"],
    };

    fn parse(words: &[&str]) -> Outcome<Parsed> {
        let owned = words
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>();
        Parsed::parse(&owned, &SPEC)
    }

    #[test]
    fn accepts_every_spelling_gh_accepts() {
        let parsed =
            parse(&["7", "--label", "a, b", "-lc", "--limit=5", "-d", "--", "-x"]).unwrap();
        assert_eq!(parsed.list("label"), ["a", "b", "c"]);
        assert_eq!(parsed.limit().unwrap(), 5);
        assert!(parsed.switch("draft"));
        assert_eq!(parsed.positional, ["7", "-x"]);
    }

    #[test]
    fn a_value_may_look_like_a_flag() {
        let parsed = parse(&["--body", "--not-a-flag"]).unwrap();
        assert_eq!(parsed.value("body"), Some("--not-a-flag"));
    }

    #[test]
    fn an_unknown_flag_or_missing_value_is_an_error() {
        assert!(parse(&["--web"]).unwrap_err().message.contains("--web"));
        assert!(parse(&["--limit"]).is_err());
        assert!(parse(&["--limit", "0"]).unwrap().limit().is_err());
    }
}
