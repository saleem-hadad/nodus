//! What needs the user on a machine, as the phone's home screen lists it
//! (27 MOB-060…MOB-069): `needs:list` answers these, and `ev:needs` carries
//! them again whenever they change.

use serde::{Deserialize, Serialize};

string_enum! {
    /// Why something needs the user (MOB-061).
    pub enum NeedKind {
        /// A Claude session waiting on them: a permission ask, a question
        /// or a picker.
        Waiting = "waiting",
        /// An `ask` form or a `show_page` page nobody has answered.
        Form = "form",
        /// A ticket whose status is `needsYou`.
        Ticket = "ticket",
        /// A view whose brain waits on them (VIEW-158).
        View = "view",
    }
}

/// One thing that needs the user (MOB-060).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Need {
    pub kind: NeedKind,
    pub project_id: String,
    pub project_name: String,
    /// The session to open: the waiting one, the one that put the form up,
    /// a ticket's latest, or a view's brain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<String>,
    /// The view: a page's own (`form`), or the view whose brain waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_id: Option<String>,
    pub title: String,
    /// When it began needing the user, in ms since the epoch.
    pub since: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_over_the_wire_in_camel_case_leaving_out_what_it_has_not() {
        let need = Need {
            kind: NeedKind::Ticket,
            project_id: "p1".into(),
            project_name: "Shop".into(),
            session_id: None,
            ticket_id: Some("t1".into()),
            view_id: None,
            title: "T-4 Add the export".into(),
            since: 1_700_000_000_000.0,
        };
        let wire = crate::json::to_string(&need).unwrap();
        assert_eq!(
            wire,
            r#"{"kind":"ticket","projectId":"p1","projectName":"Shop","ticketId":"t1","title":"T-4 Add the export","since":1700000000000}"#
        );
        assert_eq!(crate::json::from_str::<Need>(&wire).unwrap(), need);
    }
}
