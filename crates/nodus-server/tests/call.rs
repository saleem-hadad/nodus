//! Board calls (SRV-187…SRV-193): the call socket, its audio frames going
//! only to the others in the same call, a slow listener losing its oldest
//! frames without slowing anyone, leaving, disconnecting and a second
//! device, the `ev:call` roster on the main socket, setup tokens refused,
//! and the hello's `calls`.
//!
//! The real binary on loopback, as `together.rs` runs it, with three members
//! signed in already: Octo (on two devices), Alice and Bob. The projects are
//! folders on the server; no session runs.
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use nodus_domain::{CallRoster, Event, Project};
use nodus_wire::call_socket::{AudioHeader, CALL_FULL, MAX_OPUS, SPURT_START};
use nodus_wire::client::{CallClient, CallEvents, CallReceived, Client, ConnectError, Events};
use nodus_wire::{CALL_LIMIT, CALL_PATH, CallReply, Member, PROTOCOL, PresenceFrame, Request};
use serde_json::json;
use tokio_tungstenite::tungstenite::{ClientRequestBuilder, Message};

const WAIT: Duration = Duration::from_secs(20);
const DEV_TOKEN: &str = "a-dev-token";
const OCTO_TOKEN: &str = "octo-device-token";
const OCTO_PHONE_TOKEN: &str = "octo-phone-token";
const ALICE_TOKEN: &str = "alice-device-token";
const BOB_TOKEN: &str = "bob-device-token";

// ---------------------------------------------------------------------------
// The world a test runs in.

struct World {
    dir: tempfile::TempDir,
}

impl World {
    /// Signed in already, unless `members` is false: then the server waits
    /// for setup (SRV-060).
    fn new(members: bool) -> Self {
        // Short, so the host's socket path fits macOS's 104 bytes.
        let dir = tempfile::Builder::new()
            .prefix("nodus-call-")
            .tempdir_in("/tmp")
            .unwrap();
        let world = Self { dir };
        let root = world.root();
        for folder in ["home", "data", "shop", "kiosk", "sock"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        std::fs::write(
            world.data().join("env"),
            "PATH=/usr/bin:/bin\nHOME=/nowhere\nSHELL=/bin/sh\nLANG=en_US.UTF-8\n",
        )
        .unwrap();
        if members {
            world.people();
        }
        world
    }

    fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    fn data(&self) -> PathBuf {
        self.root().join("data")
    }

    fn private(&self, name: &str, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        let file = self.data().join(name);
        std::fs::write(&file, text).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    /// Octo on a laptop and a phone, Alice and Bob, signed in already.
    fn people(&self) {
        self.private("server.json", r#"{"name":"Box","setup":[]}"#);
        let members = [(1, "octo"), (100, "alice"), (200, "bob")].map(|(github_id, login)| Member {
            github_id,
            login: login.into(),
            name: None,
            avatar_url: None,
            added_by: None,
            added_at: 1.0,
        });
        self.private("members.json", &serde_json::to_string(&members).unwrap());
        let device = |id: &str, token: &str, github_id: u64| {
            json!({
                "id": id, "tokenHash": sha256_hex(token), "githubId": github_id, "name": id,
                "createdAt": 1, "lastSeenAt": 1
            })
        };
        self.private(
            "devices.json",
            &json!([
                device("d-octo", OCTO_TOKEN, 1),
                device("d-octo-phone", OCTO_PHONE_TOKEN, 1),
                device("d-alice", ALICE_TOKEN, 100),
                device("d-bob", BOB_TOKEN, 200),
            ])
            .to_string(),
        );
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nodus-server"));
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", self.root().join("home"))
            .env("NODUS_USER_DATA", self.data());
        command
    }

    /// The session host on its own, then `serve` on loopback connected to
    /// it, with a dev token for adding the projects.
    fn serve(&self) -> Server {
        let socket = self.root().join("sock/host.sock");
        let host = self
            .command()
            .args(["host", "--socket"])
            .arg(&socket)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut child = self
            .command()
            .args(["serve", "--bind", "127.0.0.1:0", "--dev-token", DEV_TOKEN, "--run-home"])
            .arg(self.root().join("home"))
            .arg("--host-socket")
            .arg(&socket)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let output = Arc::new(Mutex::new(String::new()));
        let (listening, url) = std::sync::mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        let kept = Arc::clone(&output);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(at) = line.find("listening http://") {
                    let _ = listening.send(line[at + "listening ".len()..].to_owned());
                }
                kept.lock().unwrap().push_str(&line);
                kept.lock().unwrap().push('\n');
            }
        });
        let url = url
            .recv_timeout(WAIT)
            .unwrap_or_else(|_| panic!("the server didn't listen: {}", output.lock().unwrap()));
        Server { child, host, url }
    }

    /// A project: a folder on the server.
    async fn project(&self, server: &Server, name: &str) -> Project {
        let folder = self.root().join(name);
        git(&folder, &["init", "-q"]);
        let (client, _events) = server.connect(DEV_TOKEN).await;
        client
            .call_as(&Request::ProjectsAdd {
                repo_path: folder.to_string_lossy().into_owned(),
                name: Some(name.into()),
            })
            .await
            .unwrap()
    }

    /// `nodus-server setup-code`.
    fn setup_code(&self) -> String {
        let out = self.command().arg("setup-code").output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
}

impl Drop for World {
    /// The session host outlives its server, as it should; here it goes too.
    fn drop(&mut self) {
        let _ = Command::new("pkill")
            .args(["-f", &self.root().to_string_lossy()])
            .status();
    }
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git").args(args).current_dir(dir).status().unwrap();
    assert!(status.success(), "git {args:?}");
}

fn sha256_hex(text: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct Server {
    child: Child,
    host: Child,
    url: String,
}

impl Server {
    async fn connect(&self, token: &str) -> (Client, Events) {
        Client::connect(&self.url, token).await.unwrap()
    }

    async fn call(&self, token: &str) -> Line {
        let (client, events) = CallClient::connect(&self.url, token).await.unwrap();
        Line { client, events }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        for child in [&mut self.child, &mut self.host] {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers.

/// One call socket.
struct Line {
    client: CallClient,
    events: CallEvents,
}

impl Line {
    async fn next(&mut self) -> CallReceived {
        tokio::time::timeout(WAIT, self.events.next())
            .await
            .expect("a frame in time")
            .expect("the socket open")
    }

    async fn reply(&mut self) -> CallReply {
        match self.next().await {
            CallReceived::Reply(reply) => reply,
            CallReceived::Audio(frame) => panic!("audio, not a reply: {frame:?}"),
        }
    }

    /// Joins `project`'s call: the slot it got.
    async fn join(&mut self, project: &str) -> u8 {
        assert!(self.client.join(project));
        loop {
            match self.reply().await {
                CallReply::Joined { project: joined, slot } if joined == project => return slot,
                CallReply::Left { .. } => {}
                other => panic!("not joined: {other:?}"),
            }
        }
    }

    /// The next audio frame: its header and packet.
    async fn audio(&mut self) -> (AudioHeader, Vec<u8>) {
        match self.next().await {
            CallReceived::Audio(frame) => {
                let (header, opus) = AudioHeader::read(&frame).expect("a version 1 frame");
                (header, opus.to_vec())
            }
            CallReceived::Reply(reply) => panic!("a reply, not audio: {reply:?}"),
        }
    }

    /// Nothing arrives for a while.
    async fn hears_nothing(&mut self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(self.events.try_next(), None);
    }
}

/// A frame with this sequence number and packet, claiming slot 7.
fn frame(seq: u32, opus: &[u8]) -> Vec<u8> {
    AudioHeader {
        slot: 7,
        flags: SPURT_START,
        seq,
        sent_us: now_us(),
    }
    .frame(opus)
}

fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros() as u64
}

/// The first event from now that `wanted` picks.
async fn until(events: &mut Events, wanted: impl Fn(&Event) -> bool) -> Event {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let event = tokio::time::timeout_at(deadline, events.next())
            .await
            .expect("the event in time")
            .expect("the connection open");
        if wanted(&event) {
            return event;
        }
    }
}

/// The next `ev:call` for `project` that `wanted` picks.
async fn roster(events: &mut Events, project: &str, wanted: impl Fn(&CallRoster) -> bool) -> CallRoster {
    let Event::Call(roster) = until(
        events,
        |e| matches!(e, Event::Call(r) if r.project == project && wanted(r)),
    )
    .await
    else {
        unreachable!()
    };
    roster
}

/// The `ev:call`s that have arrived, without waiting; other events are
/// passed over.
fn calls_told(events: &mut Events) -> Vec<CallRoster> {
    std::iter::from_fn(|| events.try_next())
        .filter_map(|event| match event {
            Event::Call(roster) => Some(roster),
            _ => None,
        })
        .collect()
}

/// Who's in a roster, as `login/device@slot on board`.
fn people(roster: &CallRoster) -> Vec<String> {
    roster
        .people
        .iter()
        .map(|p| {
            format!(
                "{}/{}@{} on {}",
                p.login,
                p.device,
                p.slot,
                p.board.as_deref().unwrap_or("-")
            )
        })
        .collect()
}

/// Says which board `client` is on.
fn on_board(client: &Client, project: Option<&str>) {
    let frame = PresenceFrame {
        project: project.map(str::to_owned),
        cursor: None,
        viewport: None,
    };
    assert!(client.send_text(frame.to_text()));
}

// ---------------------------------------------------------------------------
// The tests.

/// SRV-187, SRV-190: two, then three, in a call hear each other and nobody
/// else, each frame carrying its sender's slot whatever it said.
#[tokio::test(flavor = "multi_thread")]
async fn two_and_three_in_a_call_hear_only_each_other() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let kiosk = world.project(&server, "kiosk").await.id;

    let mut octo = server.call(OCTO_TOKEN).await;
    let mut alice = server.call(ALICE_TOKEN).await;
    let mut bob = server.call(BOB_TOKEN).await;
    assert_eq!(octo.join(&shop).await, 0);
    assert_eq!(alice.join(&shop).await, 1);
    assert_eq!(bob.join(&kiosk).await, 0);

    // Two: Octo's frame reaches Alice as it went, with Octo's slot.
    assert!(octo.client.send_audio(frame(1, b"octo says hi")));
    let (header, opus) = alice.audio().await;
    assert_eq!((header.slot, header.seq, header.flags), (0, 1, SPURT_START));
    assert_eq!(opus, b"octo says hi");
    assert!(alice.client.send_audio(frame(5, b"alice")));
    assert_eq!(octo.audio().await.0.slot, 1);
    // Bob, in another call, hears neither; nobody hears Bob.
    assert!(bob.client.send_audio(frame(9, b"bob")));
    bob.hears_nothing().await;
    octo.hears_nothing().await;
    alice.hears_nothing().await;

    // Three: Bob moves to the shop's call, leaving the kiosk's.
    assert!(bob.client.join(&shop));
    assert_eq!(
        bob.reply().await,
        CallReply::Left {
            project: kiosk.clone(),
            other_device: false
        }
    );
    assert_eq!(
        bob.reply().await,
        CallReply::Joined {
            project: shop.clone(),
            slot: 2
        }
    );
    assert!(octo.client.send_audio(frame(2, b"to both")));
    assert_eq!(alice.audio().await.1, b"to both");
    assert_eq!(bob.audio().await.1, b"to both");
    assert!(bob.client.send_audio(frame(10, b"bob here")));
    assert_eq!(octo.audio().await.0.slot, 2);
    assert_eq!(alice.audio().await.0.slot, 2);
    // Nobody hears themselves.
    octo.hears_nothing().await;
    bob.hears_nothing().await;
}

/// SRV-191: a listener that stops reading loses its oldest frames, and the
/// others hear every frame on time; the frames it gets later end with the
/// newest.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_listener_drops_frames_without_slowing_the_others() {
    // 1.3 MB of audio: more than Bob's own kernel takes in (macOS grows a
    // receive buffer to a few hundred KB even unread), the server's 32 KB
    // and the queue together.
    const FRAMES: u32 = 1000;
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let mut octo = server.call(OCTO_TOKEN).await;
    let mut alice = server.call(ALICE_TOKEN).await;
    octo.join(&shop).await;
    alice.join(&shop).await;

    // Bob's socket, which stops reading once he's in.
    let authority = server.url.trim_start_matches("http://");
    let stream = tokio::net::TcpStream::connect(authority).await.unwrap();
    let request = ClientRequestBuilder::new(format!("ws://{authority}{CALL_PATH}").parse().unwrap())
        .with_header("Authorization", format!("Bearer {BOB_TOKEN}"));
    let (mut bob, _) = tokio_tungstenite::client_async(request, stream).await.unwrap();
    bob.send(Message::text(json!({ "join": { "project": shop } }).to_string()))
        .await
        .unwrap();
    let joined = tokio::time::timeout(WAIT, bob.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(
        CallReply::read(joined.to_text().unwrap()),
        Some(CallReply::Joined {
            project: shop.clone(),
            slot: 2
        })
    );

    // Octo talks, a frame every 4 ms with the biggest packets; Alice hears
    // each one, in order, as it comes.
    let talking = tokio::spawn(async move {
        let packet = [0x5a; MAX_OPUS];
        for seq in 0..FRAMES {
            assert!(octo.client.send_audio(frame(seq, &packet)));
            tokio::time::sleep(Duration::from_millis(4)).await;
        }
        octo
    });
    let mut late = Duration::ZERO;
    for seq in 0..FRAMES {
        let (header, opus) = alice.audio().await;
        assert_eq!(header.seq, seq, "Alice hears every frame, in order");
        assert_eq!(opus.len(), MAX_OPUS);
        late = late.max(Duration::from_micros(now_us().saturating_sub(header.sent_us)));
    }
    let _octo = talking.await.unwrap();
    assert!(late < Duration::from_secs(1), "Alice heard a frame {late:?} late");

    // Bob reads at last: the frames from before he stalled, then a gap where
    // the server dropped the oldest, then the newest.
    let mut heard = Vec::new();
    while let Ok(Some(Ok(message))) = tokio::time::timeout(Duration::from_secs(1), bob.next()).await {
        if let Message::Binary(frame) = message {
            heard.push(AudioHeader::read(&frame).unwrap().0.seq);
        }
    }
    assert!(
        !heard.is_empty() && heard.len() < FRAMES as usize,
        "Bob heard {} frames",
        heard.len()
    );
    assert!(heard.windows(2).all(|w| w[0] < w[1]), "in order: {heard:?}");
    assert!(heard.windows(2).any(|w| w[1] - w[0] > 1), "dropped: {heard:?}");
    assert_eq!(heard.last(), Some(&(FRAMES - 1)), "the newest frames are kept");
}

/// SRV-189: leaving, disconnecting, and a member's second device taking
/// over; frames from whoever's out go nowhere. A call holds eight, and a
/// revoked device's call socket closes (SRV-188).
#[tokio::test(flavor = "multi_thread")]
async fn leaving_disconnecting_and_a_second_device() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let (watcher, mut watching) = server.connect(ALICE_TOKEN).await;
    watcher
        .call(&Request::Watch {
            projects: vec![shop.clone()],
        })
        .await
        .unwrap();

    let mut octo = server.call(OCTO_TOKEN).await;
    let mut alice = server.call(ALICE_TOKEN).await;
    let mut bob = server.call(BOB_TOKEN).await;
    octo.join(&shop).await;
    alice.join(&shop).await;
    bob.join(&shop).await;
    roster(&mut watching, &shop, |r| r.people.len() == 3).await;

    // Alice leaves: told so, and out.
    assert!(alice.client.leave());
    assert_eq!(
        alice.reply().await,
        CallReply::Left {
            project: shop.clone(),
            other_device: false
        }
    );
    let now = roster(&mut watching, &shop, |r| r.people.len() == 2).await;
    assert_eq!(people(&now), ["octo/d-octo@0 on -", "bob/d-bob@2 on -"]);
    assert!(octo.client.send_audio(frame(1, b"after alice")));
    assert_eq!(bob.audio().await.1, b"after alice");
    alice.hears_nothing().await;
    assert!(alice.client.send_audio(frame(1, b"from outside")));
    octo.hears_nothing().await;

    // Bob goes: out at once.
    drop(bob);
    let now = roster(&mut watching, &shop, |r| r.people.len() == 1).await;
    assert_eq!(people(&now), ["octo/d-octo@0 on -"]);

    // Octo's phone joins: the laptop is out, the phone in.
    alice.join(&shop).await;
    let mut phone = server.call(OCTO_PHONE_TOKEN).await;
    assert_eq!(phone.join(&shop).await, 0);
    assert_eq!(
        octo.reply().await,
        CallReply::Left {
            project: shop.clone(),
            other_device: true
        }
    );
    let now = roster(&mut watching, &shop, |r| {
        r.people.iter().any(|p| p.device == "d-octo-phone")
    })
    .await;
    assert_eq!(people(&now), ["alice/d-alice@1 on -", "octo/d-octo-phone@0 on -"]);
    assert!(octo.client.send_audio(frame(2, b"from the laptop")));
    assert!(phone.client.send_audio(frame(3, b"from the phone")));
    assert_eq!(alice.audio().await.1, b"from the phone");
    alice.hears_nothing().await;

    // Eight at most: dev connections are each their own.
    let mut devs = Vec::new();
    for slot in 2..CALL_LIMIT as u8 {
        let mut dev = server.call(DEV_TOKEN).await;
        assert_eq!(dev.join(&shop).await, slot);
        devs.push(dev);
    }
    let mut ninth = server.call(DEV_TOKEN).await;
    assert!(ninth.client.join(&shop));
    assert_eq!(
        ninth.reply().await,
        CallReply::Refused {
            project: shop.clone(),
            message: CALL_FULL.into()
        }
    );
    // An unknown project is refused too.
    assert!(ninth.client.join("no-such-project"));
    assert!(matches!(ninth.reply().await, CallReply::Refused { message, .. } if message.contains("Unknown project")));

    // Revoking Alice's device closes her call socket, as it closes the main one.
    let (octos, _) = server.connect(OCTO_TOKEN).await;
    octos
        .call(&Request::DevicesRevoke { id: "d-alice".into() })
        .await
        .unwrap();
    let closed = tokio::time::timeout(WAIT, alice.client.closed()).await.unwrap();
    assert_eq!(closed.code, Some(1008), "{closed:?}");
}

/// SRV-192: everyone watching a project hears `ev:call` as its call
/// changes, with the board each person's app is on; a socket gets it as it
/// starts watching; one watching another project doesn't.
#[tokio::test(flavor = "multi_thread")]
async fn the_roster_reaches_watchers_and_new_watchers() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let kiosk = world.project(&server, "kiosk").await.id;
    let (alice, mut alices) = server.connect(ALICE_TOKEN).await;
    alice
        .call(&Request::Watch {
            projects: vec![shop.clone()],
        })
        .await
        .unwrap();
    // Watching it gave the empty call at once.
    assert_eq!(
        calls_told(&mut alices),
        [CallRoster {
            project: shop.clone(),
            people: Vec::new()
        }]
    );

    // Octo's app is on the shop's board, and joins its call.
    let (octo_app, _octo_events) = server.connect(OCTO_TOKEN).await;
    on_board(&octo_app, Some(&shop));
    let mut octo = server.call(OCTO_TOKEN).await;
    octo.join(&shop).await;
    let now = roster(&mut alices, &shop, |r| r.people.iter().any(|p| p.board.is_some())).await;
    assert_eq!(people(&now), [format!("octo/d-octo@0 on {shop}")]);

    // Octo's app opens the kiosk's board: still in the shop's call, shown there.
    on_board(&octo_app, Some(&kiosk));
    let now = roster(&mut alices, &shop, |r| r.people[0].board.as_deref() == Some(&kiosk)).await;
    assert_eq!(now.people.len(), 1);

    // Bob starts watching: he's told who's in it before his watch is answered.
    let (bob, mut bobs) = server.connect(BOB_TOKEN).await;
    bob.call(&Request::Watch {
        projects: vec![kiosk.clone(), shop.clone()],
    })
    .await
    .unwrap();
    let mut told = calls_told(&mut bobs);
    told.sort_by(|a, b| a.project.cmp(&b.project));
    let mut expected = vec![
        CallRoster {
            project: kiosk.clone(),
            people: Vec::new(),
        },
        now.clone(),
    ];
    expected.sort_by(|a, b| a.project.cmp(&b.project));
    assert_eq!(told, expected);
    // Watching the same again tells nothing new.
    bob.call(&Request::Watch {
        projects: vec![shop.clone()],
    })
    .await
    .unwrap();
    assert_eq!(calls_told(&mut bobs), []);

    // Alice joins; Bob watches only the shop now, so a kiosk call is news to
    // nobody but its own watchers.
    let mut alice_line = server.call(ALICE_TOKEN).await;
    alice_line.join(&shop).await;
    let now = roster(&mut bobs, &shop, |r| r.people.len() == 2).await;
    assert_eq!(people(&now)[1], "alice/d-alice@1 on -");
    let (kiosk_watcher, mut kiosks) = server.connect(DEV_TOKEN).await;
    kiosk_watcher
        .call(&Request::Watch {
            projects: vec![kiosk.clone()],
        })
        .await
        .unwrap();
    assert_eq!(calls_told(&mut kiosks).len(), 1);
    octo.client.leave();
    roster(&mut bobs, &shop, |r| r.people.len() == 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        calls_told(&mut kiosks),
        [],
        "the shop's call isn't the kiosk's watchers' news"
    );

    // Everyone gone: the empty call.
    drop(alice_line);
    let now = roster(&mut bobs, &shop, |r| r.people.is_empty()).await;
    assert_eq!(now.project, shop);
}

/// SRV-188: the call socket takes a device's token; a setup token is
/// refused, though it opens the main socket.
#[tokio::test(flavor = "multi_thread")]
async fn setup_tokens_are_refused() {
    let world = World::new(false);
    let server = world.serve();
    let setup = nodus_wire::client::claim_setup(&server.url, &world.setup_code())
        .await
        .unwrap()
        .token;
    let refused = CallClient::connect(&server.url, &setup).await.err().unwrap();
    assert!(matches!(refused, ConnectError::Refused(403)), "{refused:?}");
    let (_main, _) = server.connect(&setup).await;
    let wrong = CallClient::connect(&server.url, "nobodys-token").await.err().unwrap();
    assert!(matches!(wrong, ConnectError::Refused(401)), "{wrong:?}");
}

/// SRV-187: the hello says `calls`, on the same protocol as before.
#[tokio::test(flavor = "multi_thread")]
async fn the_hello_says_calls() {
    let world = World::new(true);
    let server = world.serve();
    let hello = nodus_wire::client::hello(&server.url).await.unwrap();
    assert!(hello.calls);
    assert_eq!(hello.protocol, 2);
    assert_eq!(PROTOCOL, 2);
}
