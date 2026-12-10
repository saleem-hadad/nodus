//! `Screen` against the fake machine (27 MOB-144…MOB-149): in `states/dialog`
//! s-1's Claude asks in its terminal to run a command, in Claude Code's own
//! output, recorded. The phone opens the session as it is, reads the dialog,
//! its options and the keys that pick each one at the session's own size,
//! and its pick answers it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nodus_mobile::{Machine, MachineListener, MachineStatus, Screen, ScreenDialog, ScreenListener};
use serde_json::{Value, json};
use tokio::sync::mpsc;

#[path = "../examples/fake-machine/machine.rs"]
mod fake;

use fake::{FakeMachine, Fixtures, TOKEN};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/ios/Fixtures")
}

/// A machine listener that hears nothing the test needs.
struct Deaf;

impl MachineListener for Deaf {
    fn status(&self, _: MachineStatus) {}
    fn event(&self, _: String) {}
    fn notice(&self, _: String) {}
}

/// Each change of the dialog, as the screen tells it.
struct Dialogs(mpsc::UnboundedSender<Option<ScreenDialog>>);

impl ScreenListener for Dialogs {
    fn dialog(&self, dialog: Option<ScreenDialog>) {
        let _ = self.0.send(dialog);
    }
}

async fn next(seen: &mut mpsc::UnboundedReceiver<Option<ScreenDialog>>) -> Option<ScreenDialog> {
    tokio::time::timeout(Duration::from_secs(20), seen.recv())
        .await
        .expect("the dialog changed in time")
        .expect("the screen still open")
}

/// The calls the fake machine recorded, as `(call, args)`.
fn recorded(record: &Path) -> Vec<(String, Value)> {
    std::fs::read_to_string(record)
        .unwrap_or_default()
        .lines()
        .map(|line| {
            let call: Value = serde_json::from_str(line).unwrap();
            (call["call"].as_str().unwrap().to_owned(), call["args"].clone())
        })
        .collect()
}

/// MOB-145, MOB-146, MOB-149: a recorded permission prompt reads as its
/// question and options; picking one sends its number, and the dialog goes.
#[tokio::test]
async fn a_recorded_permission_prompt_reads_as_its_options_and_a_pick_answers_it() {
    let record = std::env::temp_dir().join(format!("nodus-mobile-screen-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&record);
    let loaded = Fixtures::load(&fixtures(), TOKEN, Some(&record))
        .unwrap()
        .in_state(Some("dialog"))
        .unwrap();
    let fake = FakeMachine::start("127.0.0.1:0", loaded).await.unwrap();
    let machine = Machine::connect(&fake.url(), TOKEN, Arc::new(Deaf));
    let (dialogs, mut seen) = mpsc::unbounded_channel();
    // Opened before the machine connects: it opens once it has.
    let screen = Screen::open(&machine, "p-shop".into(), "s-1".into(), Arc::new(Dialogs(dialogs)));

    let dialog = next(&mut seen).await.expect("a dialog");
    assert_eq!(
        dialog.question,
        [
            "Bash command",
            "",
            "  python3 -c \"print(6*7)\"",
            "  Run Python calculation",
            "",
            "This command requires approval",
            "",
            "Do you want to proceed?",
        ]
    );
    let options: Vec<_> = dialog
        .options
        .iter()
        .map(|o| (o.label.as_str(), o.number, o.picked, o.keys.as_str()))
        .collect();
    assert_eq!(
        options,
        [
            ("Yes", Some(1), true, "1"),
            ("Yes, and don’t ask again for: python3 *", Some(2), false, "2"),
            ("No", Some(3), false, "3"),
        ]
    );
    assert_eq!(dialog.foot, "Esc to cancel · Tab to amend");
    assert!(dialog.cancels);
    assert_eq!(screen.dialog(), Some(dialog));

    // MOB-147: the screen at the session's own size, which the machine said.
    let lines = screen.lines();
    assert_eq!((lines.cols, lines.rows), (100, 30));
    assert_eq!(lines.lines.len(), 30);
    assert!(lines.lines.iter().any(|line| line == " Do you want to proceed?"));

    // MOB-146: a pick sends its number; the dialog goes (MOB-149), and a
    // pick from it after that sends nothing.
    assert_eq!(screen.pick("Yes".into()).await.unwrap(), "1");
    assert_eq!(next(&mut seen).await, None);
    assert_eq!(screen.pick("No".into()).await.unwrap(), "");
    assert_eq!(screen.cancel().await.unwrap(), "");
    assert!(screen.lines().lines.iter().any(|line| line.contains("42")));
    screen.close();

    // MOB-075: opened as it is, keys written, closed; never resized.
    let calls = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let calls = recorded(&record);
            if calls.iter().any(|(call, _)| call == "session:close") {
                return calls;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the screen closed");
    let opens: Vec<_> = calls.iter().filter(|(call, _)| call == "session:open").collect();
    assert!(!opens.is_empty());
    for (_, args) in &opens {
        assert_eq!(*args, json!({ "projectId": "p-shop", "sessionId": "s-1" }));
    }
    let writes: Vec<_> = calls
        .iter()
        .filter(|(call, _)| call == "session:write")
        .map(|(_, args)| args.clone())
        .collect();
    assert_eq!(writes, [json!({ "sessionId": "s-1", "data": "1" })]);
    assert!(!calls.iter().any(|(call, _)| call == "session:resize"));
    machine.close();
    let _ = std::fs::remove_file(&record);
}

/// MOB-145: a session with no dialog on its screen tells nothing, and has
/// nothing to pick.
#[tokio::test]
async fn a_screen_without_a_dialog_has_nothing_to_pick() {
    let loaded = Fixtures::load(&fixtures(), TOKEN, None).unwrap();
    let fake = FakeMachine::start("127.0.0.1:0", loaded).await.unwrap();
    let machine = Machine::connect(&fake.url(), TOKEN, Arc::new(Deaf));
    let (dialogs, mut seen) = mpsc::unbounded_channel();
    let screen = Screen::open(&machine, "p-shop".into(), "s-1".into(), Arc::new(Dialogs(dialogs)));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(seen.try_recv().is_err(), "nothing to tell");
    assert_eq!(screen.dialog(), None);
    assert_eq!(screen.pick("Yes".into()).await.unwrap(), "");
    assert_eq!(screen.confirm().await.unwrap(), "");
    machine.close();
}
