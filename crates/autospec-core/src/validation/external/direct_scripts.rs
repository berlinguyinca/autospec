//! Gates that are a single direct script invocation.
//!
//! Extracted from `external.rs`, which is ~6970 lines and so may be edited but
//! not lengthened under the file-size ratchet. A gate whose whole body is one
//! `ToolCommand` has no reason to live in that file, and collecting them here
//! means the next one costs a line there instead of a dozen.

use std::path::Path;

use super::super::command::ToolCommand;
use super::super::results::CheckResult;
use super::{failure, run_commands};

/// The smoke test that the validation matrix itself still runs.
pub(super) fn matrix_smoke(id: &str, required: bool, root: &Path) -> CheckResult {
    run_commands(
        id,
        required,
        root,
        [
            ToolCommand::new("bash", ["tests/smoke/validation-matrix.sh"])
                .expect("validation-matrix smoke is a direct script invocation"),
        ],
    )
}

/// The Initiative layer's cross-artifact drift gate.
///
/// Its vocabulary — roles, task states, coverage states, repository
/// capabilities, CLI subcommands, registry paths — is repeated across the core
/// module, the CLI, the JSON schema, and the design document. Each copy is
/// independently valid, so drift between them is silent; the script is what
/// makes it loud.
pub(super) fn initiative_contract(id: &str, required: bool, root: &Path) -> CheckResult {
    const SCRIPT: &str = "scripts/autospec-initiative-contract.sh";
    if !root.join(SCRIPT).is_file() {
        return failure(id, required, &format!("{SCRIPT}: required file missing"));
    }
    run_commands(
        id,
        required,
        root,
        [ToolCommand::new("bash", [SCRIPT])
            .expect("the initiative contract gate is a direct script invocation")],
    )
}
