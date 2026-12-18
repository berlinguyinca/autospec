use super::*;

pub(super) fn emit(decision: Decision, spend: Option<&ResilienceSpend>) -> Result<(), CommandFailure> {
    let spend_suffix = spend.map(spend_json_suffix).unwrap_or_default();
    let (body, exit_code) = match decision {
        Decision::Available => (format!("{{\"decision\":\"available\"{spend_suffix}}}"), 0),
        Decision::Held => (format!("{{\"decision\":\"held\"{spend_suffix}}}"), 20),
        Decision::Reclaim(reason) => (
            format!(
                "{{\"decision\":\"reclaim\",\"reason\":\"{}\"{spend_suffix}}}",
                reclaim_name(reason)
            ),
            0,
        ),
        Decision::Park(reason) => (
            format!("{{\"decision\":\"park\",\"reason\":\"{reason}\"{spend_suffix}}}"),
            20,
        ),
        Decision::Reject(reason) => (
            format!("{{\"decision\":\"reject\",\"reason\":\"{reason}\"{spend_suffix}}}"),
            3,
        ),
    };
    println!("{body}");
    if exit_code == 0 {
        Ok(())
    } else {
        Err(CommandFailure::status(String::new(), exit_code))
    }
}

pub(super) fn spend_json_suffix(spend: &ResilienceSpend) -> String {
    format!(
        ",\"spend\":{{\"tokens\":{},\"issues\":{},\"filed_issues\":{},\"budget_issues\":{}}}",
        spend.tokens, spend.budget_issues, spend.filed_issues, spend.budget_issues
    )
}

pub(super) fn reclaim_name(reason: ConductorLeaseReclaim) -> &'static str {
    match reason {
        ConductorLeaseReclaim::DeadSameHostPid => "dead_same_host_pid",
        ConductorLeaseReclaim::MissingHeartbeat => "missing_heartbeat",
        ConductorLeaseReclaim::Abandoned => "abandoned",
        ConductorLeaseReclaim::ClaimedExpired => "claimed_expired",
    }
}
