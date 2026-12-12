//! Behavioural contract for [`parse_unified_diff`], pinned independently of the
//! lint policies that consume it.
//!
//! Issue #5001 flagged `parse_unified_diff` as `REPEATED_STRUCTURE_AS_CODE`:
//! five `if raw.starts_with(..)` branches each ending in `continue`, which is a
//! prefix dispatch table written as a ladder. Restructuring that into a table is
//! only safe if the observable behaviour is pinned first, and these tests are
//! that pin. They cover every prefix the ladder recognises, plus the ordering
//! interactions between them — a diff is a sequence of prefixes and the parser
//! is a fold over that sequence, so the order is part of the contract.

use autospec_core::lint::{parse_unified_diff, DiffLineKind};

fn parse(diff: &str) -> autospec_core::lint::UnifiedDiff {
    parse_unified_diff(diff).expect("diff parses")
}

#[test]
fn a_plain_modification_keeps_context_added_and_removed_lines() {
    let diff = concat!(
        "diff --git a/src/lib.rs b/src/lib.rs\n",
        "--- a/src/lib.rs\n",
        "+++ b/src/lib.rs\n",
        "@@ -1,3 +1,3 @@\n",
        " unchanged\n",
        "-old\n",
        "+new\n",
    );

    let parsed = parse(diff);

    assert_eq!(parsed.files.len(), 1);
    let file = &parsed.files[0];
    assert_eq!(file.path, "src/lib.rs");
    assert!(!file.is_new);
    assert!(!file.is_binary);
    assert_eq!(file.mode, None);

    assert_eq!(file.hunks.len(), 1);
    let hunk = &file.hunks[0];
    assert_eq!((hunk.old_start, hunk.new_start), (1, 1));
    assert_eq!(
        hunk.lines
            .iter()
            .map(|line| (line.kind, line.content.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (DiffLineKind::Context, "unchanged"),
            (DiffLineKind::Removed, "old"),
            (DiffLineKind::Added, "new"),
        ]
    );
}

#[test]
fn line_numbers_count_only_the_lines_that_share_the_other_side() {
    // Two additions and one removal: the added lines advance `new_line` twice
    // but not `old_line`, and the removed line advances `old_line` but not
    // `new_line`. Getting either filter backwards shifts every subsequent
    // number, which would silently misattribute a lint finding to the wrong
    // line.
    let diff = "diff --git a/a.rs b/a.rs\n\
                --- a/a.rs\n\
                +++ b/a.rs\n\
                @@ -10,1 +10,2 @@\n\
                +added one\n\
                +added two\n\
                -removed\n";

    let file = &parse(diff).files[0];
    let hunk = &file.hunks[0];

    let numbers: Vec<_> = hunk
        .lines
        .iter()
        .map(|line| (line.kind, line.old_line, line.new_line))
        .collect();

    assert_eq!(
        numbers,
        vec![
            (DiffLineKind::Added, None, Some(10)),
            (DiffLineKind::Added, None, Some(11)),
            (DiffLineKind::Removed, Some(10), None),
        ]
    );
}

#[test]
fn a_new_file_is_flagged_and_carries_its_declared_mode() {
    let diff = "diff --git a/new.rs b/new.rs\n\
                new file mode 100755\n\
                --- /dev/null\n\
                +++ b/new.rs\n\
                @@ -0,0 +1,1 @@\n\
                +fn main() {}\n";

    let file = &parse(diff).files[0];

    assert!(file.is_new);
    assert_eq!(file.mode, Some(0o100755));
    assert!(file.is_executable());
}

#[test]
fn a_mode_change_without_new_file_keeps_the_mode_but_not_the_flag() {
    // `new mode` reuses the same octal parser but must not set `is_new`: the
    // file already existed. Collapsing the two prefixes is the mistake this
    // guards against.
    let diff = "diff --git a/script.sh b/script.sh\n\
                old mode 100644\n\
                new mode 100755\n";

    let file = &parse(diff).files[0];

    assert!(!file.is_new);
    assert_eq!(file.mode, Some(0o100755));
}

#[test]
fn a_binary_file_is_flagged_and_accumulates_no_hunks() {
    let diff = "diff --git a/blob.bin b/blob.bin\n\
                new file mode 100644\n\
                index 0000000..1111111\n\
                GIT binary patch\n\
                literal 123\n";

    let file = &parse(diff).files[0];

    assert!(file.is_binary);
    assert!(file.hunks.is_empty());
    assert_eq!(file.changed_line_count(), 0);
}

#[test]
fn several_files_are_split_on_the_diff_git_header() {
    let diff = "diff --git a/one.rs b/one.rs\n\
                --- a/one.rs\n\
                +++ b/one.rs\n\
                @@ -1,1 +1,1 @@\n\
                -a\n\
                +b\n\
                diff --git a/two.rs b/two.rs\n\
                --- a/two.rs\n\
                +++ b/two.rs\n\
                @@ -1,1 +1,1 @@\n\
                -c\n\
                +d\n";

    let parsed = parse(diff);

    assert_eq!(
        parsed
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        vec!["one.rs", "two.rs"]
    );
    assert_eq!(parsed.files[0].removed_line_count(), 1);
    assert_eq!(parsed.files[1].removed_line_count(), 1);
}

#[test]
fn a_path_containing_the_split_separator_is_taken_at_the_first_occurrence() {
    // `split_once(" b/")` finds the FIRST occurrence, so a path that itself
    // contains " b/" is truncated at that point. That is a real limitation,
    // not something to fix silently while restructuring: pin it so a later
    // change here has to be deliberate.
    let diff = concat!(
        "diff --git a/weird b/name.rs b/weird b/name.rs\n",
        "--- a/weird b/name.rs\n",
        "+++ b/weird b/name.rs\n",
    );

    let file = &parse(diff).files[0];

    assert_eq!(file.path, "name.rs b/weird b/name.rs");
}

#[test]
fn a_rename_pair_yields_one_file_not_two() {
    let diff = "diff --git a/old.rs b/new.rs\n\
                similarity index 98%\n\
                rename from old.rs\n\
                rename to new.rs\n\
                --- a/old.rs\n\
                +++ b/new.rs\n";

    let parsed = parse(diff);

    assert_eq!(parsed.files.len(), 1);
    assert_eq!(parsed.files[0].path, "new.rs");
}

#[test]
fn a_hunk_boundary_closes_the_previous_hunk() {
    let diff = "diff --git a/a.rs b/a.rs\n\
                --- a/a.rs\n\
                +++ b/a.rs\n\
                @@ -1,1 +1,1 @@\n\
                -a\n\
                +b\n\
                @@ -20,1 +20,1 @@\n\
                -c\n\
                +d\n";

    let file = &parse(diff).files[0];

    assert_eq!(file.hunks.len(), 2);
    assert_eq!(file.hunks[0].old_start, 1);
    assert_eq!(file.hunks[1].old_start, 20);
}

#[test]
fn metadata_lines_never_become_content_lines() {
    // `---`, `+++` and the no-newline marker all start with a character that
    // would otherwise read as a removed/added line. Each is metadata.
    let diff = "diff --git a/a.rs b/a.rs\n\
                --- a/a.rs\n\
                +++ b/a.rs\n\
                @@ -1,2 +1,2 @@\n\
                \\ No newline at end of file\n\
                -a\n\
                +b\n";

    let hunk = &parse(diff).files[0].hunks[0];

    assert_eq!(hunk.lines.len(), 2);
    assert!(hunk
        .lines
        .iter()
        .all(|line| { !line.content.contains("No newline") && !line.content.starts_with('-') }));
}

#[test]
fn content_outside_any_hunk_is_dropped() {
    // A header line before any `@@` has no hunk to attach to. The parser skips
    // it rather than inventing one.
    let diff = "diff --git a/a.rs b/a.rs\n\
                index 1234567..89abcde 100644\n\
                --- a/a.rs\n\
                +++ b/a.rs\n";

    let file = &parse(diff).files[0];

    assert!(file.hunks.is_empty());
}

#[test]
fn a_malformed_hunk_header_is_reported_rather_than_guessed() {
    let diff = "diff --git a/a.rs b/a.rs\n\
                --- a/a.rs\n\
                +++ b/a.rs\n\
                @@ not-a-hunk @@\n";

    let err = parse_unified_diff(diff).expect_err("malformed header is rejected");

    assert!(err.contains("hunk"), "error names the problem: {err}");
}

#[test]
fn a_malformed_file_header_is_reported_rather_than_guessed() {
    let diff = "diff --git a/only-one-side\n";

    let err = parse_unified_diff(diff).expect_err("missing b/ side is rejected");

    assert!(
        err.contains("diff header"),
        "error names the problem: {err}"
    );
}

#[test]
fn a_diff_of_nothing_parses_to_no_files() {
    let parsed = parse("");

    assert!(parsed.files.is_empty());
}

#[test]
fn the_final_file_is_flushed_after_the_loop_ends() {
    // The trailing `finish_file` after the loop is what emits the last file.
    // Dropping it during a restructure would silently lose the only file in a
    // single-file diff.
    let diff = "diff --git a/only.rs b/only.rs\n\
                --- a/only.rs\n\
                +++ b/only.rs\n\
                @@ -1,1 +1,1 @@\n\
                -x\n\
                +y\n";

    let parsed = parse(diff);

    assert_eq!(parsed.files.len(), 1);
    assert_eq!(parsed.files[0].added_line_count(), 1);
}

#[test]
fn an_unparseable_mode_is_treated_as_absent_not_as_an_error() {
    let diff = "diff --git a/a.rs b/a.rs\n\
                new file mode not-an-octal\n\
                --- a/a.rs\n\
                +++ b/a.rs\n";

    let file = &parse(diff).files[0];

    assert!(file.is_new);
    assert_eq!(file.mode, None);
    assert!(!file.is_executable());
}
#[test]
fn an_unrecognised_line_inside_a_hunk_is_still_content() {
    // Anything without a known prefix is a content line once a hunk is open —
    // including a line that happens to start with a space the diff did not
    // emit. The refactor must not start dropping these.
    let diff = concat!(
        "diff --git a/a.rs b/a.rs
",
        "--- a/a.rs
",
        "+++ b/a.rs
",
        "@@ -1,2 +1,2 @@
",
        " index 1234567..89abcde 100644
",
        "-a
",
    );

    let hunk = &parse(diff).files[0].hunks[0];

    assert_eq!(hunk.lines.len(), 2);
    assert_eq!(hunk.lines[0].content, "index 1234567..89abcde 100644");
}

#[test]
fn a_header_line_before_any_file_is_ignored() {
    // A mode line with no enclosing file header has nowhere to attach. The
    // let-else guard skips it rather than panicking or inventing a file.
    let diff = concat!(
        "new file mode 100755
",
        "@@ -1,1 +1,1 @@
",
    );

    let parsed = parse(diff);

    assert!(parsed.files.is_empty());
}

#[test]
fn the_binary_patch_marker_matches_exactly_not_as_a_prefix() {
    // \`GIT binary patch\` has no trailing content, so it is matched exactly.
    // A prefix match would accept \`GIT binary patch literal 123\` as the
    // marker itself and then treat the payload as a header.
    let diff = concat!(
        "diff --git a/blob.bin b/blob.bin
",
        "GIT binary patch literal 123
",
    );

    let file = &parse(diff).files[0];

    // The exact marker does not fire; the line falls through as unrecognised
    // content with no hunk open, so nothing is recorded.
    assert!(!file.is_binary);
    assert!(file.hunks.is_empty());
}

#[test]
fn each_marker_has_an_observable_effect_of_its_own() {
    // Every line below was a separate branch in the ladder that preceded the
    // marker table. If the table lost one, the parser would stop acting on that
    // line and the diff would be read differently — silently.
    //
    // Each case is fed through a diff whose expected shape is stated, so a lost
    // marker changes the result rather than passing.
    let new_file = parse(concat!(
        "diff --git a/a.rs b/a.rs\n",
        "new file mode 100755\n",
    ));
    assert!(new_file.files[0].is_new);
    assert_eq!(new_file.files[0].mode, Some(0o100755));

    let old_mode = parse(concat!(
        "diff --git a/a.rs b/a.rs\n",
        "old mode 100644\n",
        "new mode 100755\n",
    ));
    assert!(!old_mode.files[0].is_new);
    assert_eq!(old_mode.files[0].mode, Some(0o100755));

    let binary = parse(concat!(
        "diff --git a/a.bin b/a.bin\n",
        "Binary files a/a.bin and b/a.bin differ\n",
    ));
    assert!(binary.files[0].is_binary);

    let patch = parse(concat!(
        "diff --git a/a.bin b/a.bin\n",
        "GIT binary patch\n",
    ));
    assert!(patch.files[0].is_binary);

    let hunked = parse(concat!(
        "diff --git a/a.rs b/a.rs\n",
        "@@ -1,1 +1,2 @@\n",
        "-a\n",
        "+b\n",
    ));
    assert_eq!(hunked.files[0].hunks.len(), 1);

    // Metadata is recognised by being absent from the content.
    let metadata = parse(concat!(
        "diff --git a/a.rs b/a.rs\n",
        "--- a/a.rs\n",
        "+++ b/a.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "\\ No newline at end of file\n",
        "-a\n",
    ));
    assert_eq!(metadata.files[0].hunks[0].lines.len(), 1);
    assert_eq!(metadata.files[0].hunks[0].lines[0].kind, DiffLineKind::Removed);

    // A second file header splits the file.
    let two = parse(concat!(
        "diff --git a/a.rs b/a.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "-a\n",
        "diff --git a/b.rs b/b.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "-b\n",
    ));
    assert_eq!(two.files.len(), 2);
}
