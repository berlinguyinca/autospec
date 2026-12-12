//! A small, dependency-free unified-diff model for deterministic policy checks.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedDiff {
    pub files: Vec<DiffFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFile {
    pub path: String,
    pub is_new: bool,
    pub is_binary: bool,
    /// The file mode as declared by `new file mode <octal>` / `old mode
    /// <octal>` / `new mode <octal>` in the diff header, when present. This is
    /// what lets a policy tell a 100755 executable from a 100644 source file
    /// without inspecting the host checkout (#4645).
    pub mode: Option<u32>,
    pub hunks: Vec<DiffHunk>,
}

impl DiffFile {
    pub fn added_lines(&self) -> impl Iterator<Item = &DiffLine> {
        self.hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter())
            .filter(|line| line.kind == DiffLineKind::Added)
    }

    pub fn added_line_count(&self) -> usize {
        self.added_lines().count()
    }

    pub fn removed_line_count(&self) -> usize {
        self.hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter())
            .filter(|line| line.kind == DiffLineKind::Removed)
            .count()
    }

    pub fn changed_line_count(&self) -> usize {
        self.added_line_count() + self.removed_line_count()
    }

    pub fn is_executable(&self) -> bool {
        self.mode == Some(0o100755)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub old_start: usize,
    pub new_start: usize,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub content: String,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
}

/// Parse the octal file mode from a git diff mode line like
/// `new file mode 100755` or `new mode 100644`. Returns `None` for a
/// malformed or missing mode so a policy never blocks on an unparseable
/// header (the file is simply treated as having no declared mode).
fn parse_file_mode(raw: &str) -> Option<u32> {
    let value = raw.rsplit(' ').next()?;
    u32::from_str_radix(value, 8).ok()
}

/// What a diff line's prefix means to the parser, before any body runs.
///
/// Git decides a line's role from its prefix, so the prefixes are collected
/// here rather than tested one `if` at a time. Two properties matter:
///
/// * the order of the variants **is** the order of the match, so a prefix that
///   could match two of them resolves to the earlier one — `new file mode`
///   must win over anything else, and `---`/`+++` metadata must not be read as
///   content;
/// * every variant is handled, so adding a prefix the parser needs to know
///   about is a compile error until it is, rather than a silent fall-through to
///   "treat it as a content line".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Header {
    /// `diff --git a/<old> b/<new>` — starts a new file.
    FileStart,
    /// `new file mode <octal>` — a new file, and it declares a mode.
    NewFileMode,
    /// `old mode` / `new mode` — a mode change on a file that already existed.
    ModeChange,
    /// `Binary files ..` / `GIT binary patch` — no textual hunks follow.
    Binary,
    /// `@@ -o,+n @@` — starts a hunk.
    HunkStart,
    /// `---`, `+++`, `\ No newline` — metadata that must not become content.
    Metadata,
    /// Anything the parser does not recognise; kept as-is by the caller.
    Other,
}

/// A marker in the git diff grammar, and what it means.
///
/// The grammar is data, so it is written as data. Each entry is one marker and
/// the variant it denotes; `Header` decides what the parser does with it.
#[derive(Debug, Clone, Copy)]
struct Marker {
    prefix: &'static str,
    /// Set when the line matches the prefix exactly rather than starting with
    /// it. `GIT binary patch` has no trailing content, so a prefix match would
    /// also accept `GIT binary patch literal 123` as a binary marker.
    exact: bool,
    header: Header,
}

/// The markers, in match order.
///
/// Order is the dispatch: the first marker that matches wins. `new file mode`
/// is listed before the mode-change markers so a new file is flagged as new as
/// well as given its mode, and the metadata markers come after the hunk marker
/// so `@@` is never mistaken for one.
const HEADER_MARKERS: &[Marker] = &[
    Marker {
        prefix: "diff --git a/",
        exact: false,
        header: Header::FileStart,
    },
    Marker {
        prefix: "new file mode ",
        exact: false,
        header: Header::NewFileMode,
    },
    Marker {
        prefix: "old mode ",
        exact: false,
        header: Header::ModeChange,
    },
    Marker {
        prefix: "new mode ",
        exact: false,
        header: Header::ModeChange,
    },
    Marker {
        prefix: "Binary files ",
        exact: false,
        header: Header::Binary,
    },
    Marker {
        prefix: "GIT binary patch",
        exact: true,
        header: Header::Binary,
    },
    Marker {
        prefix: "@@ ",
        exact: false,
        header: Header::HunkStart,
    },
    Marker {
        prefix: "--- ",
        exact: false,
        header: Header::Metadata,
    },
    Marker {
        prefix: "+++ ",
        exact: false,
        header: Header::Metadata,
    },
    Marker {
        prefix: "\\ No newline",
        exact: false,
        header: Header::Metadata,
    },
];

/// Classify a raw diff line against [`HEADER_MARKERS`]. Pure, so the dispatch
/// order can be read and tested on its own.
fn classify_header(raw: &str) -> Header {
    HEADER_MARKERS
        .iter()
        .find(|marker| {
            if marker.exact {
                raw == marker.prefix
            } else {
                raw.starts_with(marker.prefix)
            }
        })
        .map_or(Header::Other, |marker| marker.header)
}

/// Parse the subset of unified diff syntax consumed by the lint policy.
///
/// It intentionally accepts ordinary git diffs without depending on `git` or
/// the filesystem. Malformed hunk headers are reported rather than guessed.
pub fn parse_unified_diff(source: &str) -> Result<UnifiedDiff, String> {
    let mut files = Vec::new();
    let mut current_file: Option<DiffFile> = None;
    let mut current_hunk: Option<DiffHunk> = None;

    let finish_hunk = |file: &mut DiffFile, hunk: &mut Option<DiffHunk>| {
        if let Some(hunk) = hunk.take() {
            file.hunks.push(hunk);
        }
    };
    let finish_file =
        |files: &mut Vec<DiffFile>, file: &mut Option<DiffFile>, hunk: &mut Option<DiffHunk>| {
            if let Some(mut file) = file.take() {
                finish_hunk(&mut file, hunk);
                files.push(file);
            }
        };

    for raw in source.lines() {
        match classify_header(raw) {
            Header::FileStart => {
                finish_file(&mut files, &mut current_file, &mut current_hunk);
                let (_, path) = raw
                    .strip_prefix("diff --git a/")
                    .and_then(|rest| rest.split_once(" b/"))
                    .ok_or_else(|| format!("malformed diff header: {raw}"))?;
                current_file = Some(DiffFile {
                    path: path.to_string(),
                    is_new: false,
                    is_binary: false,
                    mode: None,
                    hunks: Vec::new(),
                });
            }
            Header::NewFileMode => {
                let Some(file) = current_file.as_mut() else {
                    continue;
                };
                file.is_new = true;
                file.mode = parse_file_mode(raw);
            }
            Header::ModeChange => {
                let Some(file) = current_file.as_mut() else {
                    continue;
                };
                file.mode = parse_file_mode(raw);
            }
            Header::Binary => {
                let Some(file) = current_file.as_mut() else {
                    continue;
                };
                file.is_binary = true;
            }
            Header::HunkStart => {
                let Some(file) = current_file.as_mut() else {
                    continue;
                };
                finish_hunk(file, &mut current_hunk);
                let (old_start, new_start) = parse_hunk_header(raw)?;
                current_hunk = Some(DiffHunk {
                    old_start,
                    new_start,
                    lines: Vec::new(),
                });
            }
            // Metadata and unrecognised lines carry no state: both are
            // dropped. The ladder they replaced relied on `continue` for the
            // metadata and on the `current_hunk` guard below for the rest, so
            // folding the two here keeps the behaviour and removes the guard.
            Header::Metadata | Header::Other => {}
        }

        let Some(hunk) = current_hunk.as_mut() else {
            continue;
        };
        let (kind, content) = match raw.as_bytes().first() {
            Some(b' ') => (DiffLineKind::Context, &raw[1..]),
            Some(b'+') => (DiffLineKind::Added, &raw[1..]),
            Some(b'-') => (DiffLineKind::Removed, &raw[1..]),
            _ => continue,
        };
        let old_line = match kind {
            DiffLineKind::Added => None,
            DiffLineKind::Context | DiffLineKind::Removed => Some(
                hunk.old_start
                    + hunk
                        .lines
                        .iter()
                        .filter(|line| line.kind != DiffLineKind::Added)
                        .count(),
            ),
        };
        let new_line = match kind {
            DiffLineKind::Removed => None,
            DiffLineKind::Context | DiffLineKind::Added => Some(
                hunk.new_start
                    + hunk
                        .lines
                        .iter()
                        .filter(|line| line.kind != DiffLineKind::Removed)
                        .count(),
            ),
        };
        hunk.lines.push(DiffLine {
            kind,
            content: content.to_string(),
            old_line,
            new_line,
        });
    }
    finish_file(&mut files, &mut current_file, &mut current_hunk);
    Ok(UnifiedDiff { files })
}

fn parse_hunk_header(header: &str) -> Result<(usize, usize), String> {
    let mut fields = header.split_whitespace();
    if fields.next() != Some("@@") {
        return Err(format!("malformed hunk header: {header}"));
    }
    let old = fields
        .next()
        .ok_or_else(|| format!("malformed hunk header: {header}"))?;
    let new = fields
        .next()
        .ok_or_else(|| format!("malformed hunk header: {header}"))?;
    if fields.next() != Some("@@") {
        return Err(format!("malformed hunk header: {header}"));
    }
    Ok((parse_range(old, '-')?, parse_range(new, '+')?))
}

fn parse_range(range: &str, prefix: char) -> Result<usize, String> {
    let value = range
        .strip_prefix(prefix)
        .ok_or_else(|| format!("malformed hunk range: {range}"))?;
    value
        .split_once(',')
        .map_or(value, |(start, _)| start)
        .parse::<usize>()
        .map_err(|_| format!("malformed hunk range: {range}"))
}
