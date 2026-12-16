//! Project actions, the buttons in the board's actions rail: Claude drafting
//! one from what the user describes, and running it as a session that shows
//! beside its button and goes when its turn ends.
//!
//! Ports `src/main/actions.ts`, the `actions:*` handlers in `src/main/ipc.ts`
//! and the logic of `ActionRail.tsx` and `ActionDialog.tsx`. The icons are
//! `nodus_domain::ActionIcon`.
//!
//! - [`normalize_action`] checks and trims what the window saves (ACT-001…012);
//! - [`Actions`] keeps each project's list in state.json (ACT-002,
//!   ACT-014, ACT-015);
//! - [`draft_action`] asks `claude -p` for a draft (ACT-016, ACT-019…027),
//!   [`draft_ticket`] for a rail's ticket the same way (spec 23,
//!   TICKET-011), [`draft_rail`] for a rail's setup (RAIL-182),
//!   [`guess_rails`] for guesses at what a rail could do (RAIL-180),
//!   [`judge`] for a verdict on a rail's agent check (28 CHECK-062), and
//!   [`choose_checks`], [`add_check`], [`change_checks`] and [`fix_setup`]
//!   for a rail's checks (CHECK-084…CHECK-088);
//! - [`run_args`] is a press's extra `claude` arguments (ACT-028). Starting,
//!   finishing and taking over a run are nodus-board's (`create_session`,
//!   `finish_run`, `on_done`, `claim_run`) and nodus-sessions'
//!   (`launch::for_create`, `launch::is_takeover`);
//! - [`rail`] and [`dialog`] are the rail's and the dialog's logic, for nodus-ui.

mod check_agent;
mod checks_draft;
pub mod dialog;
mod draft;
mod lists;
mod normalize;
pub mod rail;
mod rail_draft;
mod rail_suggest;
mod run;
pub mod schedule;
mod ticket_draft;

pub use check_agent::{
    AGENT_ALLOWED_TOOLS, AGENT_SCHEMA, AGENT_SYSTEM_PROMPT, AGENT_TIMEOUT, AGENT_TOOLS, AgentAsk, AgentCheckError,
    BRIEF_MAX, Changes, PR_WORDS_MAX, PullRequest, REASON_MAX, Verdict, agent_args, agent_prompt, judge, judge_with,
    read_verdict, verdict_of,
};
pub use checks_draft::{
    ADD_SCHEMA, AddedCheck, CHECK_SCHEMA, CHECKS_SCHEMA, ChecksAsk, ChecksError, ChecksRun, FIX_SCHEMA,
    FIX_SYSTEM_PROMPT, SetupFix, WHY_MAX, WORDS_MAX, add_check, add_system_prompt, change_args, change_checks,
    change_prompt, change_system_prompt, check_of, checks_now, checks_of, choose_args, choose_checks, choose_prompt,
    choose_system_prompt, fix_args, fix_prompt, fix_setup, read_added, read_checks, read_fix,
};
pub use draft::{
    DRAFT_SYSTEM_PROMPT, DRAFT_TIMEOUT, DraftError, draft_action, draft_args, draft_prompt, draft_schema_json,
    draft_with, read_draft,
};
pub use lists::{Actions, find_action, is_run};
pub use normalize::{MAX_DESCRIPTION_CHARS, MAX_NAME_CHARS, MAX_PROMPT_CHARS, clip, is_action_icon, normalize_action};
pub use rail_draft::{
    ARROWS_MAX, MORE_MAX, RAIL_SCHEMA, RAIL_SYSTEM_PROMPT, RailAsk, RailDraftError, SENTENCE_MAX, draft_rail,
    draft_rail_with, rail_draft_args, rail_draft_of, rail_prompt, read_rail_draft,
};
pub use rail_suggest::{
    GUESS_SCHEMA, GUESS_SYSTEM_PROMPT, GUESS_TIMEOUT, GUESSES_MAX, GuessAsk, GuessError, LABEL_MAX, RailGuess,
    RailGuesses, guess_args, guess_prompt, guess_rails, guess_rails_with, guesses_of, read_guesses,
};
pub use run::{run_args, run_system_prompt};
pub use ticket_draft::{
    TICKET_SCHEMA, TICKET_SYSTEM_PROMPT, TicketDraft, TicketDraftError, draft_ticket, draft_ticket_with,
    read_ticket_draft, ticket_draft_args, ticket_prompt,
};

/// Why saving, removing or copying an action failed; the text is 0.9.4's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActionError {
    /// ACT-005.
    #[error("An action needs a prompt")]
    NoPrompt,
    /// `Unknown project <id>` (ACT-014, ACT-015, BTN-005).
    #[error(transparent)]
    NotFound(#[from] nodus_store::NotFound),
    /// BTN-005: the button to copy isn't the project's any more.
    #[error("That button no longer exists")]
    Gone,
}

/// ACT-083: how an error from a command reaches the window in 0.9.4, which
/// the action dialog, the run toast, voice notices and the Changes modal show
/// as it is: `Error invoking remote method '<channel>': Error: <message>`.
pub fn remote_error(channel: &str, message: &str) -> String {
    format!("Error invoking remote method '{channel}': Error: {message}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_errors_as_electrons_ipc_does() {
        assert_eq!(
            remote_error("actions:draft", "Drafting the button took too long"),
            "Error invoking remote method 'actions:draft': Error: Drafting the button took too long"
        );
    }
}
