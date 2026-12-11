//! Edge builds (spec 30 part E): staging a copy built on this Mac
//! (EDGE-008), reading this copy's commit (EDGE-007), and no release checks
//! while edge builds are on (EDGE-003). ditto, codesign and plutil are
//! played by a fake that reads and copies real folders: an app's
//! `Contents/Info.plist` holds `key=value` lines, `Contents/team` the team
//! that signed it, and `Contents/broken` breaks its signature.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use common::*;
use nodus_domain::{EdgeBuild, UpdateState};
use nodus_updater::{
    BAD_SIGNATURE, EDGE_MAC_ONLY, LATEST_URL, NOT_EXPECTED, OFF_DEVELOPMENT, OTHER_DEVELOPER, Platform, RunOutput,
    Updater,
};

const COMMIT: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
const NEXT: &str = "b2c3d4e5f60718293a4b5c6d7e8f9012345678a1";

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// What plays the tools, as [`World::new`] takes it.
type Tools = Box<dyn Fn(&FakeSystem, &str, &[String]) -> Result<RunOutput, String> + Send + Sync>;

/// The tools, doing to the folders what the real ones would.
fn tools() -> Tools {
    Box::new(|_, program, args| {
        let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or_default();
        let ok = |stdout: String, stderr: String| Ok(RunOutput { stdout, stderr });
        match (program, arg(0)) {
            ("/bin/rm", "-rf") => {
                let _ = std::fs::remove_dir_all(arg(1));
                ok(String::new(), String::new())
            }
            ("/usr/bin/ditto", "--noqtn") => {
                copy_dir(Path::new(arg(1)), Path::new(arg(2))).map_err(|err| err.to_string())?;
                ok(String::new(), String::new())
            }
            ("/usr/bin/codesign", "--verify") => {
                if Path::new(arg(3)).join("Contents").join("broken").exists() {
                    return Err("a sealed resource is missing or invalid".into());
                }
                ok(String::new(), String::new())
            }
            ("/usr/bin/codesign", "-dv") => {
                let team = std::fs::read_to_string(Path::new(arg(1)).join("Contents").join("team"))
                    .unwrap_or_else(|_| "not set".into());
                let stderr = format!("Identifier=dev.saleem.nodus\nTeamIdentifier={team}\n");
                ok(String::new(), stderr)
            }
            ("/usr/bin/plutil", "-extract") => {
                let plist = std::fs::read_to_string(arg(5)).map_err(|err| err.to_string())?;
                let value = plist
                    .lines()
                    .find_map(|line| line.strip_prefix(&format!("{}=", arg(1))))
                    .ok_or_else(|| format!("No value at that key path or invalid key path: {}", arg(1)))?;
                ok(format!("{value}\n"), String::new())
            }
            _ => Err(format!("{program} wasn't expected: {args:?}")),
        }
    })
}

/// An app bundle at `app`: its Info.plist's `key=value` lines and its team.
fn make_app(app: &Path, plist: &[(&str, &str)], team: Option<&str>) {
    let contents = app.join("Contents");
    std::fs::create_dir_all(contents.join("MacOS")).unwrap();
    std::fs::write(contents.join("MacOS").join("Nodus"), "binary").unwrap();
    let lines: Vec<String> = plist.iter().map(|(key, value)| format!("{key}={value}")).collect();
    std::fs::write(contents.join("Info.plist"), lines.join("\n")).unwrap();
    if let Some(team) = team {
        std::fs::write(contents.join("team"), team).unwrap();
    }
}

/// A Mac world whose own copy is 1.0.61, signed by ABCDE12345.
fn world() -> World {
    let world = World::new(Platform::Mac, "1.0.61", tools());
    make_app(
        &world.system.bundle,
        &[
            ("CFBundleIdentifier", "dev.saleem.nodus"),
            ("CFBundleShortVersionString", "1.0.61"),
        ],
        Some("ABCDE12345"),
    );
    world
}

/// What bundle.sh made in the edge checkout: `dist/mac-arm64/Nodus.app`.
fn built(world: &World, name: &str, version: &str, commit: &str) -> PathBuf {
    let app = world
        .dir
        .path()
        .join(name)
        .join("dist")
        .join("mac-arm64")
        .join("Nodus.app");
    make_app(
        &app,
        &[
            ("CFBundleIdentifier", "dev.saleem.nodus"),
            ("CFBundleShortVersionString", version),
            ("NodusBuildCommit", commit),
        ],
        Some("ABCDE12345"),
    );
    app
}

fn edge(commit: &str, count: u32) -> EdgeBuild {
    EdgeBuild {
        commit: commit.into(),
        count,
        subjects: vec!["Edge builds: build main and stage it".into()],
    }
}

fn ready_edge(version: &str, build: EdgeBuild) -> UpdateState {
    UpdateState::Ready {
        version: version.into(),
        edge: Some(build),
    }
}

/// Launched; `stage_local` waits for its clean-up of earlier runs.
async fn launched(world: &World) -> std::sync::Arc<Updater> {
    world.launch()
}

#[tokio::test]
async fn edge_008_stages_a_copy_of_the_build_through_verify() {
    let world = world();
    world.app.edge.store(true, Ordering::SeqCst);
    let updater = launched(&world).await;
    let app = built(&world, "checkout", "1.0.61", COMMIT);

    updater.stage_local(&app, edge(COMMIT, 3)).await.unwrap();

    let copy = world.updates().join("edge-a1b2c3d").join("Nodus.app");
    assert_eq!(state(&updater), ready_edge("1.0.61", edge(COMMIT, 3)));
    let staged = updater.staged().unwrap();
    assert_eq!(
        (staged.version.as_str(), staged.app.as_path()),
        ("1.0.61", copy.as_path())
    );
    assert!(
        copy.join("Contents").join("MacOS").join("Nodus").is_file(),
        "copied with ditto"
    );
    assert!(app.is_dir(), "the build itself stays for the next one");
    let runs = world.system.runs();
    let ran = |program: &str, first: &str| runs.iter().any(|run| run[0] == program && run[1] == first);
    assert!(ran("/usr/bin/ditto", "--noqtn"));
    assert!(runs.contains(&vec![
        "/usr/bin/codesign".into(),
        "--verify".into(),
        "--deep".into(),
        "--strict".into(),
        copy.to_string_lossy().into_owned(),
    ]));
    assert!(ran("/usr/bin/codesign", "-dv"), "the team is compared");
    // The swap on quit is a release's, with the bundle's own version.
    updater.on_will_quit();
    let (_, args) = world.system.spawns().pop().unwrap();
    assert_eq!(args[5], copy.to_string_lossy());
    assert_eq!(args[8], "1.0.61");
    let json = serde_json::to_value(updater.status()).unwrap();
    assert_eq!(json["edge"]["commit"], COMMIT);
    assert_eq!(json["edge"]["count"], 3);
}

#[tokio::test]
async fn edge_008_holds_the_build_to_verifys_checks() {
    type Spoil = fn(&Path);
    let cases: [(&str, Spoil); 3] = [
        (BAD_SIGNATURE, |app| {
            std::fs::write(app.join("Contents").join("broken"), "").unwrap();
        }),
        (NOT_EXPECTED, |app| {
            let plist = app.join("Contents").join("Info.plist");
            let text = std::fs::read_to_string(&plist).unwrap();
            std::fs::write(plist, text.replace("dev.saleem.nodus", "dev.someone.else")).unwrap();
        }),
        (OTHER_DEVELOPER, |app| {
            std::fs::write(app.join("Contents").join("team"), "ZZZZZ99999").unwrap();
        }),
    ];
    for (message, spoil) in cases {
        let world = world();
        let updater = launched(&world).await;
        let before = state(&updater);
        let app = built(&world, "checkout", "1.0.61", COMMIT);
        spoil(&app);
        let err = updater.stage_local(&app, edge(COMMIT, 1)).await.unwrap_err();
        assert_eq!(err, message);
        assert_eq!(state(&updater), before, "{message}: the state stays");
        assert_eq!(updater.staged(), None);
        assert!(
            !world.updates().join("edge-a1b2c3d").exists(),
            "{message}: the copy is removed"
        );
    }
}

#[tokio::test]
async fn edge_010_a_build_that_doesnt_stage_keeps_the_one_staged_before() {
    let world = world();
    let updater = launched(&world).await;
    let first = built(&world, "first", "1.0.61", COMMIT);
    updater.stage_local(&first, edge(COMMIT, 2)).await.unwrap();

    let second = built(&world, "second", "1.0.61", NEXT);
    std::fs::write(second.join("Contents").join("broken"), "").unwrap();
    assert_eq!(
        updater.stage_local(&second, edge(NEXT, 5)).await.unwrap_err(),
        BAD_SIGNATURE
    );
    assert_eq!(state(&updater), ready_edge("1.0.61", edge(COMMIT, 2)));
    assert_eq!(
        updater.staged().unwrap().app,
        world.updates().join("edge-a1b2c3d").join("Nodus.app")
    );
    assert_eq!(world.update_files(), ["edge-a1b2c3d"]);

    // A newer build that checks out takes its place, and its folder.
    let third = built(&world, "third", "1.0.62", NEXT);
    updater.stage_local(&third, edge(NEXT, 6)).await.unwrap();
    assert_eq!(state(&updater), ready_edge("1.0.62", edge(NEXT, 6)));
    assert_eq!(world.update_files(), ["edge-b2c3d4e"]);
}

#[tokio::test]
async fn edge_008_stages_nothing_where_updates_are_off_or_off_a_mac() {
    let world = world().with_system(|system| system.packaged = false);
    let updater = launched(&world).await;
    let app = built(&world, "checkout", "1.0.61", COMMIT);
    assert_eq!(
        updater.stage_local(&app, edge(COMMIT, 1)).await.unwrap_err(),
        OFF_DEVELOPMENT
    );
    assert_eq!(updater.staged(), None);

    let world = World::new(Platform::Windows, "1.0.61", tools());
    let updater = world.launch();
    let app = built(&world, "checkout", "1.0.61", COMMIT);
    assert_eq!(
        updater.stage_local(&app, edge(COMMIT, 1)).await.unwrap_err(),
        EDGE_MAC_ONLY
    );
}

#[tokio::test]
async fn edge_007_this_copy_knows_its_commit_and_team() {
    let world = world();
    let updater = launched(&world).await;
    // 1.0.60 and before have no NodusBuildCommit.
    assert_eq!(updater.own_commit().await, None);
    assert_eq!(updater.own_team().await.as_deref(), Some("ABCDE12345"));

    let world = world_with_commit(COMMIT);
    let updater = launched(&world).await;
    assert_eq!(updater.own_commit().await.as_deref(), Some(COMMIT));
}

fn world_with_commit(commit: &str) -> World {
    let world = world();
    make_app(
        &world.system.bundle,
        &[
            ("CFBundleIdentifier", "dev.saleem.nodus"),
            ("CFBundleShortVersionString", "1.0.61"),
            ("NodusBuildCommit", commit),
        ],
        Some("ABCDE12345"),
    );
    world
}

#[tokio::test]
async fn edge_003_no_release_checks_while_edge_builds_are_on() {
    let world = world();
    world
        .system
        .route(LATEST_URL, Route::json(&release_json("v1.0.62", &[])));
    world.app.edge.store(true, Ordering::SeqCst);
    let updater = launched(&world).await;
    updater.check(true).await;
    assert_eq!(world.system.hits(LATEST_URL), 0);
    assert_eq!(state(&updater), UpdateState::Idle);

    // Turned off, the checks come back.
    world.app.edge.store(false, Ordering::SeqCst);
    updater.check(true).await;
    assert_eq!(world.system.hits(LATEST_URL), 1);
}
