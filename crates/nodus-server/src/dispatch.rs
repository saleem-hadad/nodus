//! Each call a server answers, made on the core's API as the window makes
//! it (SRV-024): the answer is the serde form of what the core gives, and a
//! failure the channel and message of its `CommandError`, as the window
//! would have shown them.

use nodus_core::{CommandError, CommandResult, NewTicket, Nodus, Point, RailPatch, TicketPatch};
use nodus_domain::Event;
use nodus_wire::{CallError, Request};
use serde::Serialize;
use serde_json::Value;

/// Answers one call, made by `member` (their GitHub login; none for a
/// development token): what they add on a board records them as its
/// `createdBy` (SRV-183). `watch` and `session:close` change only the
/// connection, which sees to them (SRV-026), so here they're done at once.
pub(crate) async fn answer(nodus: Nodus, member: Option<String>, request: Request) -> Result<Value, CallError> {
    let channel = request.name();
    let by = nodus.by(member.as_deref());
    match request {
        Request::ProjectsList {} => give(channel, nodus.projects().list().await),
        Request::ProjectsAdd { repo_path, name } => {
            let added = nodus.projects().add_project(&repo_path, name.as_deref());
            projects_changed(&nodus, &added);
            done(channel, added.map(|(project, _)| project))
        }
        Request::ProjectsUpdate { id, patch } => {
            let updated = nodus.projects().update(&id, patch).await;
            projects_changed(&nodus, &updated);
            done(channel, updated)
        }
        Request::ProjectsRemove { id } => {
            nodus.projects().remove(&id).await;
            projects_changed(&nodus, &Ok(()));
            DONE
        }
        Request::ProjectsStats {} => give(channel, nodus.projects().stats().await),

        Request::GroupsList {} => give(channel, nodus.groups().list().await),
        Request::GroupsCreate { name } => {
            let group = nodus.groups().create(&name).await;
            projects_changed(&nodus, &Ok(()));
            give(channel, group)
        }
        Request::GroupsUpdate { id, patch } => {
            let updated = nodus.groups().update(&id, patch).await;
            projects_changed(&nodus, &updated);
            done(channel, updated)
        }
        Request::GroupsRemove { id } => {
            nodus.groups().remove(&id).await;
            projects_changed(&nodus, &Ok(()));
            DONE
        }

        Request::BoardLoad { project_id } => done(channel, nodus.board().load(&project_id).await),
        Request::BoardSaveNodes { project_id, patches } => {
            let saved = nodus.board().save_nodes(&project_id, &patches).await;
            board_changed(&nodus, &project_id);
            done(channel, saved)
        }
        Request::BoardSaveArchive { project_id, rect } => {
            nodus.board().save_archive(&project_id, rect).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardSaveViewport { project_id, viewport } => {
            nodus.board().save_viewport(&project_id, viewport).await;
            DONE
        }
        Request::BoardRemoveNode { project_id, session_id } => {
            nodus.board().remove_node(&project_id, &session_id).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardSaveSection { project_id, section } => {
            by.board().save_section(&project_id, &section).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardRemoveSection { project_id, section_id } => {
            nodus.board().remove_section(&project_id, &section_id).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardNameSection {
            project_id,
            session_ids,
        } => done(channel, nodus.board().name_section(&project_id, &session_ids).await),
        Request::BoardSaveNote { project_id, note } => {
            by.board().save_note(&project_id, &note).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardRemoveNotes { project_id, note_ids } => {
            nodus.board().remove_notes(&project_id, &note_ids).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardSaveInk { project_id, strokes } => {
            by.board().save_ink(&project_id, &strokes).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardAddInk { project_id, strokes } => {
            by.board().add_ink(&project_id, &strokes).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardRemoveInk { project_id, ids } => {
            nodus.board().remove_ink(&project_id, &ids).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardSaveShapes { project_id, shapes } => {
            by.board().save_shapes(&project_id, &shapes).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardRemoveShapes { project_id, ids } => {
            nodus.board().remove_shapes(&project_id, &ids).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardMoveTile { project_id, id, x, y } => {
            nodus.board().move_tile(&project_id, &id, x, y).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardSeeTile { project_id, id } => {
            nodus.board().see_tile(&project_id, &id).await;
            DONE
        }
        Request::BoardSaveLinks { project_id, links } => {
            by.board().save_links(&project_id, &links).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardRemoveLinks { project_id, ids } => {
            nodus.board().remove_links(&project_id, &ids).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardSaveGroups { project_id, groups } => {
            nodus.board().save_groups(&project_id, &groups).await;
            board_changed(&nodus, &project_id);
            DONE
        }
        Request::BoardRemoveGroups { project_id, ids } => {
            nodus.board().remove_groups(&project_id, &ids).await;
            board_changed(&nodus, &project_id);
            DONE
        }

        Request::SessionCreate { project_id, opts } => {
            let created = by.sessions().create(&project_id, &opts).await;
            board_changed(&nodus, &project_id);
            done(channel, created)
        }
        Request::SessionOpen {
            project_id,
            session_id,
            cols,
            rows,
        } => done(
            channel,
            match cols.zip(rows) {
                Some((cols, rows)) => nodus.sessions().open(&project_id, &session_id, cols, rows).await,
                // 27 MOB-075: at the size it has.
                None => nodus.sessions().open_as_it_is(&project_id, &session_id).await,
            },
        ),
        // SRV-142: the member writing is whom the next prompt is from.
        Request::SessionWrite { session_id, data } => {
            by.sessions().write(&session_id, &data);
            DONE
        }
        Request::SessionSend {
            project_id,
            session_id,
            text,
        } => done(channel, by.sessions().send(&project_id, &session_id, &text).await),
        Request::SessionResize { session_id, cols, rows } => {
            nodus.sessions().resize(&session_id, cols, rows);
            DONE
        }
        Request::SessionKill { session_id } => {
            nodus.sessions().kill(&session_id).await;
            DONE
        }
        Request::SessionStop { session_ids } => {
            nodus.sessions().stop(&session_ids).await;
            DONE
        }
        Request::SessionTranscript { project_id, session_id } => {
            done(channel, nodus.sessions().transcript(&project_id, &session_id).await)
        }
        Request::SessionSummarize {
            project_id,
            session_ids,
            request_id,
            focus,
        } => done(
            channel,
            nodus
                .sessions()
                .summarize(&project_id, &session_ids, &request_id, focus.as_deref())
                .await,
        ),
        Request::SessionSearch { project_id, query } => {
            done(channel, nodus.sessions().search(&project_id, &query).await)
        }
        Request::SessionAgents { project_id, session_id } => {
            done(channel, nodus.sessions().agents(&project_id, &session_id).await)
        }
        Request::SessionAgentTranscript {
            project_id,
            session_id,
            agent_id,
        } => done(
            channel,
            nodus
                .sessions()
                .agent_transcript(&project_id, &session_id, &agent_id)
                .await,
        ),
        // SRV-166: read here, under the sessions' home, as `session:transcript` is.
        Request::SessionChat {
            project_id,
            session_id,
            file,
            offset,
        } => done(
            channel,
            nodus.sessions().chat(&project_id, &session_id, &file, offset).await,
        ),
        // SRV-167: the host's queues, which its Stop hook hands over.
        Request::SessionQueue { session_id } => give(channel, nodus.sessions().queue(&session_id)),
        Request::SessionSetQueue { session_id, items } => {
            done(channel, nodus.sessions().set_queue(&session_id, items).await)
        }
        Request::SessionEnqueue { session_id, text } => done(channel, by.sessions().enqueue(&session_id, &text).await),
        // 16 QUEUE-018: the wait for `Continue.` is this core's.
        Request::SessionCancelContinue { session_id } => {
            done(channel, nodus.sessions().cancel_continue(&session_id).await)
        }

        Request::ViewsCreate { project_id, opts } => done(channel, by.views().create(&project_id, &opts).await),
        Request::ViewsSave { project_id, patch } => {
            let saved = nodus.views().save(&project_id, &patch).await;
            board_changed(&nodus, &project_id);
            done(channel, saved)
        }
        Request::ViewsRemove { project_id, view_id } => {
            let removed = nodus.views().remove(&project_id, &view_id).await;
            board_changed(&nodus, &project_id);
            done(channel, removed)
        }
        Request::ViewsRestore { project_id, view_id } => {
            let restored = nodus.views().restore(&project_id, &view_id).await;
            board_changed(&nodus, &project_id);
            done(channel, restored)
        }
        Request::ViewsCall {
            project_id,
            view_id,
            method,
            args,
        } => done(channel, nodus.views().call(&project_id, &view_id, &method, &args).await),
        Request::ViewsReport {
            project_id,
            view_id,
            report,
        } => {
            nodus.views().report(&project_id, &view_id, &report);
            DONE
        }
        Request::ViewsApprove {
            project_id,
            view_id,
            name,
            allow,
        } => done(
            channel,
            nodus.views().approve(&project_id, &view_id, &name, allow).await,
        ),
        Request::ViewsRefresh { project_id, view_id } => {
            done(channel, nodus.views().refresh(&project_id, &view_id).await)
        }
        Request::ViewsAsk {
            project_id,
            view_id,
            prompt,
        } => done(channel, nodus.views().ask(&project_id, &view_id, &prompt).await),
        Request::ViewsBrain { project_id, view_id } => done(channel, nodus.views().brain(&project_id, &view_id).await),
        Request::ViewsSchedules { project_id, view_id } => {
            done(channel, nodus.views().schedules(&project_id, &view_id).await)
        }
        // The views say the board changed, as an approval does.
        Request::ViewsSetEvery {
            project_id,
            view_id,
            key,
            every,
        } => done(
            channel,
            nodus.views().set_every(&project_id, &view_id, &key, every).await,
        ),

        // SRV-128: a card's own worktree when it's named.
        Request::GitStatus { project_id, session_id } => {
            done(channel, nodus.git_for(session_id.as_deref()).status(&project_id).await)
        }
        Request::GitDiff {
            project_id,
            file,
            session_id,
        } => done(
            channel,
            nodus.git_for(session_id.as_deref()).diff(&project_id, &file).await,
        ),
        Request::GitLog {
            project_id,
            limit,
            session_id,
        } => done(
            channel,
            nodus.git_for(session_id.as_deref()).log(&project_id, limit).await,
        ),

        Request::ActionsSave { project_id, action } => done(channel, nodus.actions().save(&project_id, &action).await),
        Request::ActionsRemove { project_id, action_id } => {
            done(channel, nodus.actions().remove(&project_id, &action_id).await)
        }
        // BTN-005, BTN-060: a copy onto another of the server's projects.
        Request::ActionsCopy {
            project_id,
            action_id,
            to_project_id,
        } => done(
            channel,
            nodus.actions().copy(&project_id, &action_id, &to_project_id).await,
        ),
        Request::GoalsCreate { project_id, goal } => done(channel, nodus.goals().create(&project_id, &goal).await),
        Request::GoalsChange { project_id, id, patch } => {
            done(channel, nodus.goals().change(&project_id, &id, &patch).await)
        }
        Request::GoalsCheckIn { project_id, id } => done(channel, nodus.goals().check_in(&project_id, &id).await),
        Request::GoalsRemove { project_id, id } => {
            nodus.goals().remove(&project_id, &id).await;
            DONE
        }

        // SRV-221: rails, with the core as the window has it; what a
        // member makes records them (SRV-228).
        Request::RailsCreate { project_id, at, middle } => {
            let made = by.rails().create(&project_id, at.map(point), middle.map(point)).await;
            changed(&nodus, &project_id, channel, made)
        }
        Request::RailsChange {
            project_id,
            rail_id,
            patch,
        } => match nodus_core::rail_args::<RailPatch>(channel, patch) {
            Ok(patch) => {
                let changed_rail = by.rails().change(&project_id, &rail_id, &patch).await;
                changed(&nodus, &project_id, channel, changed_rail)
            }
            Err(err) => done(channel, Err::<(), _>(err)),
        },
        Request::RailsRemove { project_id, rail_id } => {
            let removed = by.rails().remove(&project_id, &rail_id).await;
            changed(&nodus, &project_id, channel, removed)
        }
        Request::RailsClear { project_id, rail_id } => {
            let cleared = by.rails().clear(&project_id, &rail_id).await;
            changed(&nodus, &project_id, channel, cleared)
        }
        Request::RailsAddTicket {
            project_id,
            rail_id,
            ticket,
        } => match nodus_core::rail_args::<NewTicket>(channel, ticket) {
            Ok(ticket) => {
                let added = by.rails().add_ticket(&project_id, &rail_id, &ticket).await;
                changed(&nodus, &project_id, channel, added)
            }
            Err(err) => done(channel, Err::<(), _>(err)),
        },
        Request::RailsDraftTicket {
            project_id,
            rail_id,
            sentence,
        } => done(channel, by.rails().draft_ticket(&project_id, &rail_id, &sentence).await),
        // RAIL-193: guessed here and kept in this core's memory, so every
        // member gets the same guesses from one run (RAIL-181).
        Request::RailsSuggest {
            project_id,
            rail_id,
            next,
        } => done(channel, by.rails().suggest(&project_id, &rail_id, next).await),
        // RAIL-193: drafted and applied here; the member's app puts the
        // step in their history.
        Request::RailsDraftRail {
            project_id,
            rail_id,
            sentence,
        } => {
            let drafted = by.rails().draft_rail(&project_id, &rail_id, &sentence).await;
            changed(&nodus, &project_id, channel, drafted)
        }
        // 28 CHECK-131, CHECK-133: chosen or changed and applied here; the
        // member's app puts the step in their history.
        Request::RailsDraftChecks { project_id, rail_id } => {
            let set = by.rails().draft_checks(&project_id, &rail_id).await;
            changed(&nodus, &project_id, channel, set)
        }
        Request::RailsChangeChecks {
            project_id,
            rail_id,
            words,
            add,
        } => {
            let set = by.rails().change_checks(&project_id, &rail_id, &words, add).await;
            changed(&nodus, &project_id, channel, set)
        }
        Request::RailsRestore { project_id, rail } => {
            match nodus_core::rail_args::<nodus_domain::BoardRail>(channel, rail) {
                Ok(rail) => {
                    let back = by.rails().restore(&project_id, &rail).await;
                    changed(&nodus, &project_id, channel, back)
                }
                Err(err) => done(channel, Err::<(), _>(err)),
            }
        }
        Request::RailsChangeTicket {
            project_id,
            ticket_id,
            patch,
        } => match nodus_core::rail_args::<TicketPatch>(channel, patch) {
            Ok(patch) => {
                let changed_ticket = by.rails().change_ticket(&project_id, &ticket_id, &patch).await;
                changed(&nodus, &project_id, channel, changed_ticket)
            }
            Err(err) => done(channel, Err::<(), _>(err)),
        },
        Request::RailsRemoveTicket { project_id, ticket_id } => {
            let removed = by.rails().remove_ticket(&project_id, &ticket_id).await;
            changed(&nodus, &project_id, channel, removed)
        }
        Request::RailsNoteToTicket {
            project_id,
            rail_id,
            note_ids,
        } => {
            let made = by.rails().note_to_ticket(&project_id, &rail_id, &note_ids).await;
            changed(&nodus, &project_id, channel, made)
        }
        Request::RailsTakeSession {
            project_id,
            rail_id,
            session_id,
            step,
        } => {
            let taken = by
                .rails()
                .take_session(&project_id, &rail_id, &session_id, step.as_deref())
                .await;
            changed(&nodus, &project_id, channel, taken)
        }
        Request::RailsRetry {
            project_id,
            ticket_id,
            note,
        } => {
            let retried = by.rails().retry(&project_id, &ticket_id, note.as_deref()).await;
            changed(&nodus, &project_id, channel, retried)
        }
        Request::RailsMarkDone { project_id, ticket_id } => {
            let marked = by.rails().mark_done(&project_id, &ticket_id).await;
            changed(&nodus, &project_id, channel, marked)
        }
        Request::RailsMoveTicket {
            project_id,
            ticket_id,
            rail_id,
        } => {
            let moved = by.rails().move_ticket(&project_id, &ticket_id, &rail_id).await;
            changed(&nodus, &project_id, channel, moved)
        }
        Request::RailsTicketToBoard {
            project_id,
            ticket_id,
            at,
        } => {
            let moved = by.rails().ticket_to_board(&project_id, &ticket_id, point(at)).await;
            changed(&nodus, &project_id, channel, moved)
        }
        Request::RailsAddLooseTicket { project_id, at, ticket } => {
            match nodus_core::rail_args::<NewTicket>(channel, ticket) {
                Ok(ticket) => {
                    let added = by.rails().add_loose_ticket(&project_id, point(at), &ticket).await;
                    changed(&nodus, &project_id, channel, added)
                }
                Err(err) => done(channel, Err::<(), _>(err)),
            }
        }
        Request::RailsStartHere { project_id, ticket_id } => {
            let started = by.rails().start_here(&project_id, &ticket_id).await;
            changed(&nodus, &project_id, channel, started)
        }
        Request::RailsSetTransfer {
            project_id,
            link_id,
            transfer,
        } => {
            let set = by.rails().set_transfer(&project_id, &link_id, transfer).await;
            changed(&nodus, &project_id, channel, set)
        }

        // SRV-241: the board's coordinator, with the core as the window has
        // it; it's the board's, started by nobody (SRV-242).
        Request::CoordinatorCreate { project_id, opts } => {
            let created = by.coordinator().create(&project_id, &opts).await;
            changed(&nodus, &project_id, channel, created)
        }
        Request::CoordinatorInside {
            project_id,
            session_id,
            inside,
        } => {
            let set = by.coordinator().set_inside(&project_id, &session_id, inside).await;
            changed(&nodus, &project_id, channel, set)
        }
        Request::CoordinatorMember {
            project_id,
            session_id,
            member,
        } => {
            let set = by.coordinator().set_member(&project_id, &session_id, member).await;
            changed(&nodus, &project_id, channel, set)
        }
        Request::CoordinatorStop { project_id } => {
            let stopped = by.coordinator().stop(&project_id).await;
            changed(&nodus, &project_id, channel, stopped)
        }
        Request::ActionsDraft {
            project_id,
            description,
        } => done(channel, nodus.actions().draft(&project_id, &description).await),

        // MOB-060, MOB-067: what needs the member, on every project here.
        Request::NeedsList {} => give(channel, by.needs()),
        // MOB-071, MOB-072: Claude's guess here, over a phone's projects
        // from every machine it has.
        Request::CaptureGuess {
            text,
            projects,
            default_project_id,
        } => give(
            channel,
            nodus
                .capture()
                .guess_for_phone(&text, &projects, default_project_id.as_deref())
                .await,
        ),

        Request::Watch { .. } | Request::SessionClose { .. } => DONE,

        // The server's own, answered by calls.rs with who's asking.
        Request::SetupStatus {}
        | Request::SetupName { .. }
        | Request::SetupDone { .. }
        | Request::MembersList {}
        | Request::MembersInvite { .. }
        | Request::MembersRemove { .. }
        | Request::DevicesList {}
        | Request::DevicesRevoke { .. }
        | Request::AuditList {}
        | Request::ServerInfo {}
        | Request::ServerUpdate {}
        | Request::GithubInstallations {}
        | Request::GithubReplaceKey { .. }
        | Request::GithubRepos {}
        | Request::ProjectsAddGithub { .. }
        | Request::AccountsList {}
        | Request::AccountsAdd { .. }
        | Request::AccountsRename { .. }
        | Request::AccountsRemove { .. } => Err(CallError::new(channel, nodus_wire::NOT_AVAILABLE)),
    }
}

/// What a command with nothing to give answers: `null`.
const DONE: Result<Value, CallError> = Ok(Value::Null);

/// A spot from the wire, as the core takes it.
fn point(spot: nodus_wire::Spot) -> Point {
    Point { x: spot.x, y: spot.y }
}

/// A rail or coordinator command's result as an answer, after which
/// everyone watching the board hears it changed, whatever the result
/// (SRV-221, SRV-241).
fn changed<T: Serialize>(
    nodus: &Nodus,
    project_id: &str,
    channel: &str,
    result: CommandResult<T>,
) -> Result<Value, CallError> {
    board_changed(nodus, project_id);
    done(channel, result)
}

/// A command's result as an answer.
pub(crate) fn done<T: Serialize>(channel: &str, result: CommandResult<T>) -> Result<Value, CallError> {
    match result {
        Ok(value) => give(channel, value),
        Err(err) => Err(CallError::new(err.channel, err.message)),
    }
}

/// What a command that can't fail gave, as an answer.
fn give<T: Serialize>(channel: &str, value: T) -> Result<Value, CallError> {
    serde_json::to_value(value).map_err(|err| CallError::new(channel, err.to_string()))
}

/// One member changed a board: everyone watching it hears, and loads it
/// again (SRV-184), since the one who changed it isn't the only one
/// showing it. The last write to each thing wins.
fn board_changed(nodus: &Nodus, project_id: &str) {
    nodus.emit(Event::BoardChanged {
        project_id: project_id.to_owned(),
    });
}

/// The projects or groups changed: every connected app hears of it, since
/// the one that changed them isn't the only one showing them.
fn projects_changed<T>(nodus: &Nodus, result: &Result<T, CommandError>) {
    if result.is_ok() {
        nodus.emit(Event::ProjectsChanged);
    }
}
