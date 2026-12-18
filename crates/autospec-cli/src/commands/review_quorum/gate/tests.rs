use super::*;

fn required(text: &str) -> bool {
    read_opinion(text).map_or(true, |o| o.required)
}

#[test]
fn only_an_explicit_false_opts_out() {
    for text in [
        "review_quorum:\n  required: true\n",
        "review_quorum:\n  required: \"true\"\n",
        "review_quorum:\n  required: 'true'\n",
        "review_quorum:\n  required: True\n",
        "review_quorum:\n  required: yes\n",
        "review_quorum:\n  required:   true   # why\n",
        "review_quorum: {required: true}\n",
        "review_quorum: {required: \"false\"}\n",
        "review_quorum:\n  required: false\n  required: true\n",
        "review_quorum:\n  required: true\n  required: false\n",
        "review_quorum:\n  other: 1\n",
        "review_quorum:\n",
        "review_quorum: yes\n",
        "review_quorum: \"false\"\n",
        "review_quorum:\r\n  required: true\r\n",
        "review_quorum:\n  required: false\nreview_quorum:\n  required: false\n",
        "review_quorum: false\nherdr:\n  enabled: true\n",
        "herdr: {enabled: true}\n",
        "x: [\nreview_quorum: false\n",
        "- a\n- b\n",
    ] {
        assert!(required(text), "must be required: {text:?}");
    }
    for text in [
        "",
        "# nothing\n---\n",
        "version: 1\n",
        "review_quorum:\n  required: false\n",
        "review_quorum:\n  required: False\n",
        "review_quorum: {required: false}\n",
        "review_quorum: false\n",
        "review_quorum:\r\n  required: false\r\n",
        "review_quorum:\n  required: false # opted out\nother:\n  required: true\n",
        "herdr:\n  enabled: false\nreview_quorum:\n  required: false\n",
    ] {
        assert!(
            !required(text),
            "explicit opt-out must not be required: {text:?}"
        );
    }
}

#[test]
fn a_mention_that_is_not_a_key_is_required_not_opted_out() {
    // The config text can contain the word `review_quorum` without containing
    // the key: a comment, a value, a nested key under something else. That is
    // not an operator stating a policy, and it must never read as an opt-out.
    //
    // `read_opinion` reaches this through two independent paths — the `stated`
    // flag and the assume-the-worst rule further down — and this pins that
    // they agree: a stray mention yields `required`, whatever `stated` says.
    for text in [
        "# review_quorum is configured elsewhere\nherdr:\n  enabled: false\n",
        "note: see review_quorum for details\n",
        "other:\n  review_quorum: 1\n",
    ] {
        let op = read_opinion(text).unwrap_or_default();
        assert!(
            op.required,
            "a stray mention must not opt out: {text:?} gave required={}",
            op.required
        );
        // And it must not be able to reach the opted-out branch, which is
        // `!required && stated`. Stating that directly rather than reasoning
        // about it from the two flags.
        assert!(
            op.required || !op.stated,
            "stray mention reached the opt-out path: {text:?}"
        );
    }
}

#[test]
fn settings_are_read_from_the_block_and_validated() {
    let op = read_opinion(
        "review_quorum:\n  required: true\n  attestation_key_file: /etc/k\n  max_report_age_seconds: 60\n",
    )
    .unwrap();
    assert_eq!(op.key_file.as_deref(), Some("/etc/k"));
    assert_eq!(op.max_age, Some(60));
    for bad in [
        "review_quorum:\n  max_report_age_seconds: 0\n",
        "review_quorum:\n  max_report_age_seconds: soon\n",
        "review_quorum:\n  attestation_key_file: a\n  attestation_key_file: b\n",
        "review_quorum:\n  attestation_key_file: [a]\n",
    ] {
        assert!(read_opinion(bad).is_err(), "{bad:?}");
    }
}
