//! Board calls (SRV-187…SRV-193): the call socket, its audio frames going
//! only to the others in the same call, a slow listener losing its oldest
//! frames without slowing anyone, leaving, disconnecting and a second
//! device, the `ev:call` roster on the main socket, setup tokens refused,
//! and the hello's `calls`. The audio over UDP (SRV-194…SRV-199), with a
//! test client of its own: probes, two on UDP, a call mixing UDP and the
//! call socket, datagrams dropped, tickets ending, and apps and servers
//! from before. Then the app's side (UI-343…UI-348): app cores
//! on stand-in voice units joining, hearing, muting, moving and leaving,
//! and a voice prompt showing in the roster. And the phone's (27 S19):
//! nodus-mobile's `CallLink` beside a Mac app, with a stand-in for the
//! phone's audio engine.
//!
//! The real binary on loopback, as `together.rs` runs it, with three members
//! signed in already: Octo (on two devices), Alice and Bob. The projects are
//! folders on the server; no session runs.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use nodus_core::{
    CallAudio, CallFuture, CallPhase, EnvSource, HostLauncher, MICROPHONE_REFUSED, MyCall, NO_CALL_HERE, Nodus,
    NodusConfig, SafeStorage,
};
use nodus_domain::{CallRoster, Event, Project, ServerState};
use nodus_mobile as phone;
use nodus_voice::call::{Call as VoiceCall, CallDevice, CallError as VoiceCallError, CallTap};
use nodus_wire::call_socket::{
    AUDIO_HEADER, AudioHeader, CALL_FULL, Datagram, MAX_DATAGRAM, MAX_OPUS, Probe, ProbeKind, SPURT_START, TICKET_LEN,
    Ticket, UdpOffer, datagram, read_datagram,
};
use nodus_wire::client::{CallClient, CallEvents, CallReceived, Client, ConnectError, Events};
use nodus_wire::{CALL_LIMIT, CALL_PATH, CallReply, Member, PROTOCOL, PresenceFrame, Request};
use serde_json::json;
use tokio::sync::broadcast;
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
        self.serve_on("127.0.0.1:0")
    }

    /// [`World::serve`] on an address of its own.
    fn serve_on(&self, bind: &str) -> Server {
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
            .args(["serve", "--bind", bind, "--dev-token", DEV_TOKEN, "--run-home"])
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
        Line {
            client,
            events,
            offer: None,
        }
    }

    /// The port it listens on.
    fn port(&self) -> u16 {
        self.url.rsplit(':').next().unwrap().parse().unwrap()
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
    /// The last `joined`'s UDP offer.
    offer: Option<UdpOffer>,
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
                CallReply::Joined {
                    project: joined,
                    slot,
                    udp,
                } if joined == project => {
                    self.offer = udp;
                    return slot;
                }
                CallReply::Left { .. } => {}
                other => panic!("not joined: {other:?}"),
            }
        }
    }

    /// UDP for the call it joined, as `joined` offered it (SRV-194).
    async fn udp(&self) -> Udp {
        let offer = self.offer.expect("joined offered UDP");
        Udp::open(self.client.udp_address(&offer), offer.ticket).await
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

/// An app's UDP for its call (SRV-194): a socket of its own, sending to the
/// server's offer, every datagram starting with its ticket.
struct Udp {
    socket: tokio::net::UdpSocket,
    ticket: Ticket,
    probes: u32,
}

/// What came in over UDP.
#[derive(Debug, PartialEq)]
enum Heard {
    Audio(AudioHeader, Vec<u8>),
    Answer(Probe),
}

impl Udp {
    async fn open(server: std::net::SocketAddr, ticket: Ticket) -> Self {
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.connect(server).await.unwrap();
        Self {
            socket,
            ticket,
            probes: 0,
        }
    }

    /// The same app on another address, as after its network changed.
    async fn moved(&self) -> Self {
        Self::open(self.socket.peer_addr().unwrap(), self.ticket).await
    }

    /// `body` after the ticket.
    async fn send(&self, body: &[u8]) {
        self.send_raw(&datagram(&self.ticket, body)).await;
    }

    async fn send_raw(&self, datagram: &[u8]) {
        assert_eq!(self.socket.send(datagram).await.unwrap(), datagram.len());
    }

    /// An audio frame, claiming slot 7.
    async fn talk(&self, seq: u32, opus: &[u8]) {
        self.send(&frame(seq, opus)).await;
    }

    fn next_probe(&mut self, kind: ProbeKind) -> Probe {
        self.probes += 1;
        Probe {
            kind,
            seq: self.probes,
            sent_us: now_us(),
        }
    }

    /// Sends a probe of `kind`, and waits for its answer, which echoes it.
    async fn answered(&mut self, kind: ProbeKind) {
        let probe = self.next_probe(kind);
        self.send(&probe.body()).await;
        assert_eq!(self.heard().await, Heard::Answer(probe.answer()));
    }

    /// Sends a probe of `kind`, which nothing answers.
    async fn unanswered(&mut self, kind: ProbeKind) {
        let probe = self.next_probe(kind);
        self.send(&probe.body()).await;
        self.hears_nothing().await;
    }

    /// Says it hears over UDP: answered, and the call comes this way.
    async fn on(&mut self) {
        self.answered(ProbeKind::On).await;
    }

    /// The next datagram, which must carry this app's ticket.
    async fn heard(&self) -> Heard {
        let mut buffer = vec![0; MAX_DATAGRAM + 1];
        let length = tokio::time::timeout(WAIT, self.socket.recv(&mut buffer))
            .await
            .expect("a datagram in time")
            .unwrap();
        let (ticket, carried) = read_datagram(&buffer[..length]).expect("a datagram this build reads");
        assert_eq!(ticket, self.ticket, "the datagram carries the app's own ticket");
        match carried {
            Datagram::Audio(frame) => {
                let (header, opus) = AudioHeader::read(frame).expect("a version 1 frame");
                Heard::Audio(header, opus.to_vec())
            }
            Datagram::Probe(probe) => Heard::Answer(probe),
        }
    }

    /// The next audio datagram: its header and packet.
    async fn audio(&self) -> (AudioHeader, Vec<u8>) {
        match self.heard().await {
            Heard::Audio(header, opus) => (header, opus),
            other => panic!("not audio: {other:?}"),
        }
    }

    /// Nothing arrives for a while.
    async fn hears_nothing(&self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut buffer = [0; MAX_DATAGRAM + 1];
        let got = self.socket.try_recv(&mut buffer);
        assert!(
            matches!(&got, Err(err) if err.kind() == std::io::ErrorKind::WouldBlock),
            "heard {:?}",
            got.map(|length| read_datagram(&buffer[..length]))
        );
    }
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
    let joined = bob.reply().await;
    assert!(
        matches!(&joined, CallReply::Joined { project, slot: 2, .. } if *project == shop),
        "{joined:?}"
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
    let joined = CallReply::read(joined.to_text().unwrap());
    assert!(
        matches!(&joined, Some(CallReply::Joined { project, slot: 2, .. }) if *project == shop),
        "{joined:?}"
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

// ---------------------------------------------------------------------------
// The audio over UDP (SRV-194…SRV-199).

/// SRV-194…SRV-196: `joined` offers UDP on the server's port with a ticket
/// of each socket's own. Probes are answered, echoing them; a `try` leaves
/// the app hearing on its call socket, and an `on` moves it to UDP, at the
/// address its latest datagram came from.
#[tokio::test(flavor = "multi_thread")]
async fn probes_are_answered_and_say_where_the_app_hears() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let mut octo = server.call(OCTO_TOKEN).await;
    let mut alice = server.call(ALICE_TOKEN).await;
    octo.join(&shop).await;
    alice.join(&shop).await;
    let (octos, alices) = (octo.offer.unwrap(), alice.offer.unwrap());
    assert_eq!((octos.port, alices.port), (server.port(), server.port()));
    assert_ne!(octos.ticket, alices.ticket);
    // Joining the call it's in again keeps its ticket.
    assert!(octo.client.join(&shop));
    assert!(matches!(octo.reply().await, CallReply::Joined { udp: Some(offer), .. } if offer == octos));

    // A try is answered, and Octo still hears on his call socket.
    let mut octo_udp = octo.udp().await;
    octo_udp.answered(ProbeKind::Try).await;
    octo_udp.answered(ProbeKind::Try).await;
    assert!(alice.client.send_audio(frame(1, b"to the socket")));
    assert_eq!(octo.audio().await.1, b"to the socket");
    octo_udp.hears_nothing().await;

    // On: the call comes over UDP, and nothing on the socket.
    octo_udp.on().await;
    assert!(alice.client.send_audio(frame(2, b"over udp")));
    let (header, opus) = octo_udp.audio().await;
    assert_eq!((header.slot, header.seq, opus.as_slice()), (1, 2, &b"over udp"[..]));
    octo.hears_nothing().await;

    // His network changes: the latest datagram's address is where it goes.
    let mut moved = octo_udp.moved().await;
    moved.on().await;
    assert!(alice.client.send_audio(frame(3, b"to the new address")));
    assert_eq!(moved.audio().await.1, b"to the new address");
    octo_udp.hears_nothing().await;

    // A try says he's back on the socket.
    moved.answered(ProbeKind::Try).await;
    assert!(alice.client.send_audio(frame(4, b"back on the socket")));
    assert_eq!(octo.audio().await.1, b"back on the socket");
    moved.hears_nothing().await;
}

/// SRV-196: two on UDP hear each other over it, each frame with its
/// sender's slot written in whatever it claimed, and nobody else does.
#[tokio::test(flavor = "multi_thread")]
async fn two_on_udp_hear_each_other_with_their_slots() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let kiosk = world.project(&server, "kiosk").await.id;
    let mut octo = server.call(OCTO_TOKEN).await;
    let mut alice = server.call(ALICE_TOKEN).await;
    let mut bob = server.call(BOB_TOKEN).await;
    assert_eq!(octo.join(&shop).await, 0);
    assert_eq!(alice.join(&shop).await, 1);
    bob.join(&kiosk).await;
    let mut octo_udp = octo.udp().await;
    let mut alice_udp = alice.udp().await;
    let mut bob_udp = bob.udp().await;
    octo_udp.on().await;
    alice_udp.on().await;
    bob_udp.on().await;

    octo_udp.talk(1, b"octo says hi").await;
    let (header, opus) = alice_udp.audio().await;
    assert_eq!((header.slot, header.seq, header.flags), (0, 1, SPURT_START));
    assert_eq!(opus, b"octo says hi");
    alice_udp.talk(5, b"alice").await;
    let (header, opus) = octo_udp.audio().await;
    assert_eq!((header.slot, header.seq, opus.as_slice()), (1, 5, &b"alice"[..]));
    // The biggest frame goes through whole.
    let packet = [0x5a; MAX_OPUS];
    octo_udp.talk(2, &packet).await;
    assert_eq!(alice_udp.audio().await.1, packet);

    // Bob, in another call, hears neither; nobody hears Bob, or themselves;
    // and nothing comes on the call sockets.
    bob_udp.talk(9, b"bob").await;
    for udp in [&octo_udp, &alice_udp, &bob_udp] {
        udp.hears_nothing().await;
    }
    for line in [&mut octo, &mut alice, &mut bob] {
        line.hears_nothing().await;
    }
}

/// SRV-197: a call mixes the two. Octo and Bob are on UDP and Alice on her
/// call socket; each hears the others the way they hear. Audio on Octo's
/// call socket takes him back to it at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_mixed_call_hears_both_ways() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let mut octo = server.call(OCTO_TOKEN).await;
    let mut alice = server.call(ALICE_TOKEN).await;
    let mut bob = server.call(BOB_TOKEN).await;
    octo.join(&shop).await;
    alice.join(&shop).await;
    bob.join(&shop).await;
    let mut octo_udp = octo.udp().await;
    let mut bob_udp = bob.udp().await;
    octo_udp.on().await;
    bob_udp.on().await;

    // UDP in: to Alice's socket and Bob's UDP.
    octo_udp.talk(1, b"from udp").await;
    let (header, opus) = alice.audio().await;
    assert_eq!((header.slot, opus.as_slice()), (0, &b"from udp"[..]));
    let (header, opus) = bob_udp.audio().await;
    assert_eq!((header.slot, opus.as_slice()), (0, &b"from udp"[..]));

    // The call socket in: to both on UDP.
    assert!(alice.client.send_audio(frame(7, b"from the socket")));
    let (header, opus) = octo_udp.audio().await;
    assert_eq!(
        (header.slot, header.seq, opus.as_slice()),
        (1, 7, &b"from the socket"[..])
    );
    let (header, opus) = bob_udp.audio().await;
    assert_eq!((header.slot, opus.as_slice()), (1, &b"from the socket"[..]));
    for udp in [&octo_udp, &bob_udp] {
        udp.hears_nothing().await;
    }
    alice.hears_nothing().await;
    octo.hears_nothing().await;

    // Octo talks on his call socket: he hears there from now on.
    assert!(octo.client.send_audio(frame(2, b"octo on the socket")));
    assert_eq!(alice.audio().await.1, b"octo on the socket");
    assert_eq!(bob_udp.audio().await.1, b"octo on the socket");
    bob_udp.talk(3, b"bob to octo").await;
    assert_eq!(octo.audio().await.1, b"bob to octo");
    assert_eq!(alice.audio().await.1, b"bob to octo");
    octo_udp.hears_nothing().await;
}

/// SRV-198: a datagram whose ticket no socket in a call has, one too big or
/// too short, and an answer sent to the server go nowhere, unanswered; the
/// call goes on.
#[tokio::test(flavor = "multi_thread")]
async fn datagrams_with_an_unknown_ticket_or_too_big_are_dropped() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let mut octo = server.call(OCTO_TOKEN).await;
    let mut alice = server.call(ALICE_TOKEN).await;
    octo.join(&shop).await;
    alice.join(&shop).await;
    let mut octo_udp = octo.udp().await;
    let mut alice_udp = alice.udp().await;
    octo_udp.on().await;
    alice_udp.on().await;

    // Not a ticket the server gave: no answer, and nobody hears it.
    let address = octo.client.udp_address(&octo.offer.unwrap());
    let mut stranger = Udp::open(address, Ticket([0x42; TICKET_LEN])).await;
    stranger.unanswered(ProbeKind::Try).await;
    stranger.unanswered(ProbeKind::On).await;
    stranger.talk(1, b"who's this").await;
    alice_udp.hears_nothing().await;
    alice.hears_nothing().await;

    // One byte too big, much too big, and too short to have a slot.
    let mut big = datagram(&octo_udp.ticket, &frame(2, &[0x5a; MAX_OPUS]));
    assert_eq!(big.len(), MAX_DATAGRAM);
    big.push(0);
    octo_udp.send_raw(&big).await;
    octo_udp.send(&frame(3, &[0x5a; 4000])).await;
    octo_udp.send(&[1]).await;
    octo_udp.send_raw(&octo_udp.ticket.0).await;
    // Too short a probe, a kind the server doesn't know, and an answer.
    let short = octo_udp.next_probe(ProbeKind::Try).body();
    octo_udp.send(&short[..10]).await;
    let mut unknown = octo_udp.next_probe(ProbeKind::Try).body();
    unknown[1] = 9;
    octo_udp.send(&unknown).await;
    octo_udp.unanswered(ProbeKind::Answer).await;
    alice_udp.hears_nothing().await;
    alice.hears_nothing().await;

    // The biggest that fits still goes, and the probes still work.
    alice_udp.on().await;
    octo_udp.talk(4, &[0x5a; MAX_OPUS]).await;
    let (header, opus) = alice_udp.audio().await;
    assert_eq!((header.seq, opus.len()), (4, MAX_OPUS));
    assert_eq!(AUDIO_HEADER + MAX_OPUS + TICKET_LEN, MAX_DATAGRAM);
    octo_udp.on().await;
}

/// SRV-195: a ticket lasts for one stay in a call. Leaving, disconnecting,
/// another device taking over and a revoked device each end it: its
/// datagrams go nowhere, unanswered. Joining again gives a new one.
#[tokio::test(flavor = "multi_thread")]
async fn leaving_disconnecting_another_device_and_revoking_end_the_ticket() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let (watcher, mut watching) = server.connect(DEV_TOKEN).await;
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
    let mut octo_udp = octo.udp().await;
    let mut alice_udp = alice.udp().await;
    let mut bob_udp = bob.udp().await;
    for udp in [&mut octo_udp, &mut alice_udp, &mut bob_udp] {
        udp.on().await;
    }
    // Each roster in turn, so a wait never ends on an earlier one.
    roster(&mut watching, &shop, |r| r.people.len() == 3).await;

    // Alice leaves: her ticket is dead.
    assert!(alice.client.leave());
    assert!(matches!(alice.reply().await, CallReply::Left { .. }));
    roster(&mut watching, &shop, |r| r.people.len() == 2).await;
    alice_udp.unanswered(ProbeKind::On).await;
    alice_udp.talk(1, b"after leaving").await;
    octo_udp.hears_nothing().await;
    bob_udp.hears_nothing().await;
    octo.hears_nothing().await;
    bob.hears_nothing().await;
    // In again: a new ticket, and the old one stays dead.
    alice.join(&shop).await;
    roster(&mut watching, &shop, |r| r.people.len() == 3).await;
    let mut alice_again = alice.udp().await;
    assert_ne!(alice_again.ticket, alice_udp.ticket);
    alice_udp.unanswered(ProbeKind::Try).await;
    alice_again.on().await;
    bob_udp.on().await;
    octo_udp.talk(2, b"welcome back").await;
    assert_eq!(alice_again.audio().await.1, b"welcome back");
    assert_eq!(bob_udp.audio().await.1, b"welcome back");

    // Bob's socket goes: so does his ticket.
    drop(bob);
    roster(&mut watching, &shop, |r| r.people.len() == 2).await;
    bob_udp.unanswered(ProbeKind::On).await;
    bob_udp.talk(3, b"from the grave").await;
    octo_udp.hears_nothing().await;
    alice_again.hears_nothing().await;
    octo.hears_nothing().await;
    alice.hears_nothing().await;

    // Octo's phone takes over: the laptop's ticket is dead.
    let mut phone = server.call(OCTO_PHONE_TOKEN).await;
    phone.join(&shop).await;
    assert!(matches!(octo.reply().await, CallReply::Left { other_device: true, .. }));
    octo_udp.unanswered(ProbeKind::On).await;
    roster(&mut watching, &shop, |r| {
        r.people.iter().any(|p| p.device == "d-octo-phone")
    })
    .await;
    let mut phone_udp = phone.udp().await;
    phone_udp.on().await;
    octo_udp.talk(4, b"from the laptop").await;
    alice_again.hears_nothing().await;
    alice.hears_nothing().await;
    alice_again.on().await;
    phone_udp.talk(5, b"from the phone").await;
    assert_eq!(alice_again.audio().await.1, b"from the phone");

    // Revoking Alice's device closes her call socket, and ends her ticket.
    let (octos, _) = server.connect(OCTO_TOKEN).await;
    octos
        .call(&Request::DevicesRevoke { id: "d-alice".into() })
        .await
        .unwrap();
    let closed = tokio::time::timeout(WAIT, alice.client.closed()).await.unwrap();
    assert_eq!(closed.code, Some(1008), "{closed:?}");
    roster(&mut watching, &shop, |r| r.people.iter().all(|p| p.login != "alice")).await;
    alice_again.unanswered(ProbeKind::On).await;
    alice_again.talk(6, b"revoked").await;
    phone_udp.hears_nothing().await;
    phone.hears_nothing().await;
}

/// SRV-194: an app from before UDP reads `joined` as it always did, and
/// hears everyone on its call socket, those on UDP too; they hear it.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_from_before_joins_and_hears_on_its_call_socket() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await.id;
    let mut octo = server.call(OCTO_TOKEN).await;
    octo.join(&shop).await;
    let mut octo_udp = octo.udp().await;
    octo_udp.on().await;

    // Bob's app from before: the call socket and its `joined`, as it read it.
    #[derive(Debug, PartialEq, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    enum OldReply {
        Joined { project: String, slot: u8 },
    }
    let authority = server.url.trim_start_matches("http://");
    let stream = tokio::net::TcpStream::connect(authority).await.unwrap();
    let request = ClientRequestBuilder::new(format!("ws://{authority}{CALL_PATH}").parse().unwrap())
        .with_header("Authorization", format!("Bearer {BOB_TOKEN}"));
    let (mut bob, _) = tokio_tungstenite::client_async(request, stream).await.unwrap();
    bob.send(Message::text(json!({ "join": { "project": shop } }).to_string()))
        .await
        .unwrap();
    let joined = tokio::time::timeout(WAIT, bob.next()).await.unwrap().unwrap().unwrap();
    let text = joined.to_text().unwrap();
    assert!(text.contains(r#""udp":"#), "the new server offers it: {text}");
    assert_eq!(
        serde_json::from_str::<OldReply>(text).unwrap(),
        OldReply::Joined {
            project: shop.clone(),
            slot: 1
        }
    );

    // Octo on UDP to Bob's socket, and back.
    octo_udp.talk(1, b"hello old app").await;
    let heard = loop {
        match tokio::time::timeout(WAIT, bob.next()).await.unwrap().unwrap().unwrap() {
            Message::Binary(frame) => break frame,
            _ => continue,
        }
    };
    let (header, opus) = AudioHeader::read(&heard).unwrap();
    assert_eq!((header.slot, opus), (0, &b"hello old app"[..]));
    bob.send(Message::binary(frame(9, b"hello udp"))).await.unwrap();
    let (header, opus) = octo_udp.audio().await;
    assert_eq!((header.slot, opus.as_slice()), (1, &b"hello udp"[..]));
}

/// SRV-194, SRV-199: a server from before has no UDP: the new app's
/// `CallClient` reads its `joined`, which has no offer, as joined, with
/// none.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_app_reads_a_server_from_before_as_no_udp() {
    let url = a_call_socket_from_before(ALICE_TOKEN).await;
    let (client, mut events) = CallClient::connect(&url, ALICE_TOKEN).await.unwrap();
    assert!(client.join("p1"));
    let reply = tokio::time::timeout(WAIT, events.next()).await.unwrap().unwrap();
    assert_eq!(
        reply,
        CallReceived::Reply(CallReply::Joined {
            project: "p1".into(),
            slot: 0,
            udp: None
        })
    );
}

/// A call socket as a server before UDP had it, for `token`: it proves it
/// keeps the token (SRV-030), then answers each join with slot 0, in the
/// words it used.
async fn a_call_socket_from_before(token: &'static str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.unwrap_or(0) == 1 {
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let nonce = head
            .strip_prefix("GET /api/prove?")
            .and_then(|query| query.split(['&', ' ']).find_map(|part| part.strip_prefix("nonce=")))
            .expect("a proof asked for first");
        let body = json!({ "proof": nodus_wire::proof(&nodus_wire::secret_hash(token), nonce) }).to_string();
        let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        stream.write_all(answer.as_bytes()).await.unwrap();
        // The upgrade comes next on the same connection.
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Text(text) = message
                && text.contains("join")
            {
                let joined = Message::text(r#"{"joined":{"project":"p1","slot":0}}"#);
                socket.send(joined).await.unwrap();
            }
        }
    });
    url
}

// ---------------------------------------------------------------------------
// The app's side (UI-343…UI-347): app cores, each with a stand-in for the
// voice unit, joining the server's calls through `nodus.calls()`.

/// A stand-in for the voice unit: a quiet room captured 10 ms at a time,
/// and the call's mix taken as a speaker takes it, on the real clock. What
/// a test feeds the call stands in for the room while it lasts.
struct StandIn {
    allowed: bool,
    tap: Tap,
}

/// The call's tap once an app's call has started, for a test to record a
/// voice prompt on (VOICE-047).
type Tap = Arc<Mutex<Option<Arc<CallTap>>>>;

impl CallAudio for StandIn {
    fn allowed(&self) -> CallFuture<'_, bool> {
        Box::pin(std::future::ready(self.allowed))
    }

    fn start(&self) -> Result<VoiceCall, VoiceCallError> {
        let kept = Arc::clone(&self.tap);
        VoiceCall::with_device(
            move |tap| {
                *kept.lock().unwrap() = Some(Arc::clone(&tap));
                Ok(Box::new(Room::start(tap)))
            },
            Box::new(nodus_voice::call::now_us),
        )
    }
}

struct Room {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Room {
    fn start(tap: Arc<CallTap>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let mut out = [0f32; 480];
            let mut next = std::time::Instant::now();
            let mut at = 0;
            while !stopping.load(Ordering::SeqCst) {
                tap.input(&room(at, 480));
                tap.output(&mut out);
                at += 480;
                next += Duration::from_millis(10);
                std::thread::sleep(next.saturating_duration_since(std::time::Instant::now()));
            }
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl CallDevice for Room {
    fn set_muted(&self, _muted: bool) {}

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// `n` samples from sample `from` on of quiet room noise, with a voice
/// saying syllables (180 ms on, 70 ms off, its loudest at −22 dBFS) over
/// it when `loud`.
fn voice(from: usize, n: usize, loud: bool) -> Vec<f32> {
    use std::f32::consts::{PI, TAU};
    let gain = if loud { 10f32.powf(-22.0 / 20.0) / 0.883 } else { 0.0 };
    let mut seed = 99u32 ^ from as u32;
    (from..from + n)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            let syllable = t % 0.25;
            let env = if syllable < 0.18 {
                (PI * syllable / 0.18).sin()
            } else {
                0.0
            };
            let phase = TAU * (130.0 * t - 12.0 / (TAU * 3.0) * (TAU * 3.0 * t).cos());
            let v: f32 = (1..12).map(|h| (phase * h as f32).sin() / h as f32).sum();
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.005;
            gain * env * v + noise
        })
        .collect()
}

fn room(from: usize, n: usize) -> Vec<f32> {
    voice(from, n, false)
}

/// A second of talking.
fn talking() -> Vec<f32> {
    voice(0, 48_000, true)
}

/// The tests that talk through Opus both ways take turns: in a debug build,
/// two at once under the full run's load drop frames and miss their
/// deadlines.
static TALKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The app runs no sessions of its own here: its host is never started.
struct NoHost;

impl HostLauncher for NoHost {
    fn start(&self, _paths: &nodus_host_proto::HostPaths) -> std::io::Result<()> {
        Err(std::io::Error::other("no local sessions in this test"))
    }
}

/// An app's core, headless, with a data folder of its own and the voice
/// unit stood in for: the microphone `allowed` or not.
async fn app(world: &World, name: &str, allowed: bool) -> Nodus {
    tapped_app(world, name, allowed).await.0
}

/// [`app`], and its call's tap once it has one.
async fn tapped_app(world: &World, name: &str, allowed: bool) -> (Nodus, Tap) {
    let tap = Tap::default();
    let home = world.root().join(format!("{name}-home"));
    let vars: std::collections::BTreeMap<String, String> = [
        ("PATH", "/usr/bin:/bin".to_owned()),
        ("HOME", home.display().to_string()),
        ("SHELL", "/bin/sh".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let env = nodus_platform::Env::with_vars(vars, Some(&home)).await;
    let nodus = Nodus::start(NodusConfig {
        env: EnvSource::Given(env),
        home,
        host_launcher: Some(Arc::new(NoHost)),
        secrets: Some(Arc::new(SafeStorage::with_mac_password(b"a test password"))),
        call_audio: Some(Arc::new(StandIn {
            allowed,
            tap: Arc::clone(&tap),
        })),
        ..NodusConfig::new(world.root().join(name), tokio::runtime::Handle::current())
    })
    .unwrap();
    nodus.launch().await.unwrap();
    (nodus, tap)
}

/// An app signed in to the server at `url` as `token`'s member, with
/// `projects` linked, once it's connected; and its events from then on.
async fn signed_in(
    world: &World,
    url: &str,
    name: &str,
    token: &str,
    projects: &[&Project],
) -> (Nodus, broadcast::Receiver<Event>) {
    let app = app(world, name, true).await;
    let events = app.subscribe();
    link(&app, url, token, projects).await;
    (app, events)
}

/// Adds the server at `url` with `token`, and links `projects` once it's
/// connected.
async fn link(app: &Nodus, url: &str, token: &str, projects: &[&Project]) {
    let added = app.servers().add(url, token).await.unwrap();
    let deadline = tokio::time::Instant::now() + WAIT;
    while app.servers().status(&added.id).map(|s| s.state) != Some(ServerState::Connected) {
        assert!(tokio::time::Instant::now() < deadline, "never connected");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for project in projects {
        app.servers().link(&added.id, &project.id).await.unwrap();
    }
}

/// The app's call once `wanted` says so.
async fn my_call(app: &Nodus, wanted: impl Fn(Option<&MyCall>) -> bool) -> Option<MyCall> {
    let mut watch = app.calls().watch();
    tokio::time::timeout(WAIT, watch.wait_for(|call| wanted(call.as_ref())))
        .await
        .expect("the call as wanted in time")
        .unwrap()
        .clone()
}

/// The next `ev:call` the app passes on for `project` that `wanted` picks.
async fn app_roster(
    events: &mut broadcast::Receiver<Event>,
    project: &str,
    wanted: impl Fn(&CallRoster) -> bool,
) -> CallRoster {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let event = tokio::time::timeout_at(deadline, events.recv())
            .await
            .expect("the roster in time")
            .unwrap();
        if let Event::Call(roster) = event
            && roster.project == project
            && wanted(&roster)
        {
            return roster;
        }
    }
}

/// The message of the next `ev:call-ended` the app passes on, and its project.
async fn call_ended(events: &mut broadcast::Receiver<Event>) -> (String, String) {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let event = tokio::time::timeout_at(deadline, events.recv())
            .await
            .expect("the call to end in time")
            .unwrap();
        if let Event::CallEnded { project_id, message } = event {
            return (project_id, message);
        }
    }
}

/// How many of `slot`'s frames the app has had, and played.
fn heard(app: &Nodus, slot: u8) -> (u64, u64) {
    app.calls()
        .stats(&[slot])
        .first()
        .map_or((0, 0), |(_, stats)| (stats.received, stats.played))
}

/// Waits until `slot`'s counts in `app` pass `received` and `played`.
async fn hears(app: &Nodus, slot: u8, received: u64, played: u64) {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let now = heard(app, slot);
        if now.0 >= received && now.1 >= played {
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "heard {now:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// UI-344…UI-347: two apps join a board's call muted, hear each other once
/// unmuted, see each other's levels, stay in while one opens another board,
/// and leave; one call at a time; the server going ends the call.
#[tokio::test(flavor = "multi_thread")]
async fn two_apps_talk_mute_move_and_leave() {
    let _turn = TALKING.lock().await;
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await;
    let kiosk = world.project(&server, "kiosk").await;
    let (alice, _) = signed_in(&world, &server.url, "alice", ALICE_TOKEN, &[&shop, &kiosk]).await;
    let (bob, mut bobs) = signed_in(&world, &server.url, "bob", BOB_TOKEN, &[&shop, &kiosk]).await;
    assert!(alice.servers().list().await.iter().all(|s| s.calls));

    // UI-344: in, muted.
    alice.calls().join(&shop.id).await.unwrap();
    let mine = alice.calls().current().unwrap();
    assert_eq!(mine.phase, CallPhase::In);
    assert!(mine.muted);
    assert_eq!((mine.project_id.as_str(), mine.slot), (shop.id.as_str(), Some(0)));
    bob.calls().join(&shop.id).await.unwrap();
    let roster = app_roster(&mut bobs, &shop.id, |r| r.people.len() == 2).await;
    assert_eq!(people(&roster), ["alice/d-alice@0 on -", "bob/d-bob@1 on -"]);

    // Muted, Alice's talking goes nowhere.
    assert!(alice.calls().feed(&talking()));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(heard(&bob, 0), (0, 0));

    // Unmuted, Bob hears her, and her level shows on his side.
    alice.calls().set_muted(false);
    my_call(&alice, |c| c.is_some_and(|c| !c.muted)).await;
    assert!(alice.calls().feed(&talking()));
    my_call(&bob, |c| c.is_some_and(|c| c.level(0) > 0.2)).await;
    hears(&bob, 0, 40, 40).await;
    let (received, _) = heard(&bob, 0);

    // Bob opens the kiosk's board: still in the shop's call, and hearing it.
    bob.board().presence(&kiosk.id, None, None);
    let roster = app_roster(&mut bobs, &shop.id, |r| r.people.iter().any(|p| p.board.is_some())).await;
    assert_eq!(people(&roster)[1], format!("bob/d-bob@1 on {}", kiosk.id));
    assert_eq!(bob.calls().current().unwrap().project_id, shop.id);
    assert!(alice.calls().feed(&talking()));
    hears(&bob, 0, received + 40, 0).await;

    // Alice leaves: out at once, and gone from Bob's call.
    alice.calls().leave();
    assert_eq!(alice.calls().current(), None);
    app_roster(&mut bobs, &shop.id, |r| r.people.len() == 1).await;
    my_call(&bob, |c| c.is_some_and(|c| c.levels.iter().all(|(slot, _)| *slot != 0))).await;

    // One call at a time: joining the kiosk's takes Bob out of the shop's.
    bob.calls().join(&kiosk.id).await.unwrap();
    assert_eq!(bob.calls().current().unwrap().project_id, kiosk.id);
    app_roster(&mut bobs, &shop.id, |r| r.people.is_empty()).await;

    // The server goes: Bob is out, and told why.
    drop(server);
    let (project, message) = call_ended(&mut bobs).await;
    assert_eq!(project, kiosk.id);
    assert_eq!(message, "You’re out of the call. The server can’t be reached.");
    assert_eq!(bob.calls().current(), None);
}

/// UI-344, UI-347: the microphone refused keeps the app out of the call;
/// the member joining from their other device takes it out, saying so; a
/// local board has no call.
#[tokio::test(flavor = "multi_thread")]
async fn no_microphone_another_device_and_no_call_here() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await;

    let refused = app(&world, "refused", false).await;
    link(&refused, &server.url, ALICE_TOKEN, &[&shop]).await;
    let err = refused.calls().join(&shop.id).await.unwrap_err();
    assert_eq!(err.message, MICROPHONE_REFUSED);
    assert_eq!(refused.calls().current(), None);

    let (laptop, mut laptops) = signed_in(&world, &server.url, "laptop", OCTO_TOKEN, &[&shop]).await;
    let (phone, _) = signed_in(&world, &server.url, "phone", OCTO_PHONE_TOKEN, &[&shop]).await;
    laptop.calls().join(&shop.id).await.unwrap();
    phone.calls().join(&shop.id).await.unwrap();
    let (project, message) = call_ended(&mut laptops).await;
    assert_eq!(project, shop.id);
    assert_eq!(message, "You’re in the call on another device now.");
    assert_eq!(laptop.calls().current(), None);
    assert_eq!(phone.calls().current().unwrap().phase, CallPhase::In);

    let err = laptop.calls().join("no-such-project").await.unwrap_err();
    assert_eq!(err.message, NO_CALL_HERE);
}

/// UI-348: while a voice prompt records in Alice's call, the roster says
/// so on Bob's side, until it stops.
#[tokio::test(flavor = "multi_thread")]
async fn a_voice_prompt_shows_in_the_roster() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await;
    let (alice, tap) = tapped_app(&world, "alice", true).await;
    link(&alice, &server.url, ALICE_TOKEN, &[&shop]).await;
    let (bob, mut bobs) = signed_in(&world, &server.url, "bob", BOB_TOKEN, &[&shop]).await;
    alice.calls().join(&shop.id).await.unwrap();
    bob.calls().join(&shop.id).await.unwrap();
    let roster = app_roster(&mut bobs, &shop.id, |r| r.people.len() == 2).await;
    assert!(roster.people.iter().all(|p| !p.prompting));

    let tap = tap.lock().unwrap().clone().expect("Alice's call started");
    let prompting = |r: &CallRoster| {
        r.people
            .iter()
            .map(|p| (p.login.clone(), p.prompting))
            .collect::<Vec<_>>()
    };
    tap.set_prompting(true);
    my_call(&alice, |c| c.is_some_and(|c| c.prompting)).await;
    let roster = app_roster(&mut bobs, &shop.id, |r| r.people.iter().any(|p| p.prompting)).await;
    assert_eq!(prompting(&roster), [("alice".into(), true), ("bob".into(), false)]);
    tap.set_prompting(false);
    let roster = app_roster(&mut bobs, &shop.id, |r| r.people.iter().all(|p| !p.prompting)).await;
    assert_eq!(roster.people.len(), 2);
}

/// UI-343: a server whose hello doesn't say `calls` (one from before) has
/// none: the app knows, and won't join.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_from_before_has_no_calls() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let before = hello_without_calls(listener, &server.url).await;
    let (app, _) = signed_in(&world, &before, "alice", ALICE_TOKEN, &[&shop]).await;
    assert!(app.servers().list().await.iter().all(|s| !s.calls));
    let err = app.calls().join(&shop.id).await.unwrap_err();
    assert_eq!(err.message, nodus_remote::NO_CALLS);
    assert_eq!(app.calls().current(), None);
}

/// A front for `upstream` on `listener` that answers `GET /api/hello` as a
/// server from before calls would, without `calls`, and passes everything
/// else on.
async fn hello_without_calls(listener: tokio::net::TcpListener, upstream: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let url = format!("http://{}", listener.local_addr().unwrap());
    let upstream = upstream.trim_start_matches("http://").to_owned();
    let hello = nodus_wire::client::hello(&format!("http://{upstream}")).await.unwrap();
    let body = json!({
        "name": format!("{} (before calls)", hello.name), "version": hello.version,
        "protocol": hello.protocol, "needsSetup": false, "features": hello.features
    })
    .to_string();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                continue;
            };
            let (upstream, body) = (upstream.clone(), body.clone());
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                if head.starts_with(b"GET /api/hello") {
                    let answer = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(answer.as_bytes()).await;
                    return;
                }
                let Ok(mut there) = tokio::net::TcpStream::connect(&upstream).await else {
                    return;
                };
                if there.write_all(&head).await.is_ok() {
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut there).await;
                }
            });
        }
    });
    url
}

// ---------------------------------------------------------------------------
// The phone's side (27 MOB-240…MOB-252, S19): nodus-mobile's `CallLink` on a
// `Machine`, with a stand-in for the app's audio engine, in a call with a
// Mac app core.

/// What a phone's machine and its call tell the app: whether it's
/// connected, the rosters, the call's states and how it ended.
#[derive(Default)]
struct PhoneEars {
    connected: AtomicBool,
    rosters: Mutex<Vec<CallRoster>>,
    states: Mutex<Vec<phone::CallState>>,
    /// Once it ended: why, or nothing after Leave.
    ended: Mutex<Option<Option<String>>>,
}

impl phone::MachineListener for PhoneEars {
    fn status(&self, status: phone::MachineStatus) {
        let connected = status.state == phone::ConnectionState::Connected;
        self.connected.store(connected, Ordering::SeqCst);
    }

    fn event(&self, event: String) {
        if let Ok(Event::Call(roster)) = nodus_domain::json::from_str::<Event>(&event) {
            self.rosters.lock().unwrap().push(roster);
        }
    }

    fn notice(&self, _notice: String) {}
}

impl phone::CallListener for PhoneEars {
    fn changed(&self, state: phone::CallState) {
        self.states.lock().unwrap().push(state);
    }

    fn ended(&self, message: Option<String>) {
        *self.ended.lock().unwrap() = Some(message);
    }
}

impl PhoneEars {
    /// The phone's machine at `url` with Octo's phone token, once it's
    /// connected, watching `projects`.
    async fn connect(self: &Arc<Self>, url: &str, projects: &[&Project]) -> Arc<phone::Machine> {
        let machine = phone::Machine::connect(url, OCTO_PHONE_TOKEN, Arc::clone(self) as _);
        waits_for(|| self.connected.load(Ordering::SeqCst), "the phone to connect").await;
        machine.watch(projects.iter().map(|p| p.id.clone()).collect());
        machine
    }

    /// Joins `project`'s call on `machine`, hearing it here.
    fn join(self: &Arc<Self>, machine: &Arc<phone::Machine>, project: &str) -> Arc<phone::CallLink> {
        phone::CallLink::join(machine, project.to_owned(), Arc::clone(self) as _).unwrap()
    }

    /// The call's latest state, once `wanted` says so of it.
    async fn state(&self, wanted: impl Fn(&phone::CallState) -> bool) -> phone::CallState {
        let latest = || self.states.lock().unwrap().last().cloned();
        waits_for(|| latest().is_some_and(|s| wanted(&s)), "the phone's call as wanted").await;
        latest().unwrap()
    }

    /// Why the call ended, once it has.
    async fn ended(&self) -> Option<String> {
        waits_for(|| self.ended.lock().unwrap().is_some(), "the phone's call to end").await;
        self.ended.lock().unwrap().clone().unwrap()
    }
}

/// Waits until `what` is true.
async fn waits_for(what: impl Fn() -> bool, why: &str) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !what() {
        assert!(tokio::time::Instant::now() < deadline, "waited too long for {why}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The app's audio engine, stood in for: the room its microphone hears 10
/// ms at a time, with a voice over it while `talking`, and the call's mix
/// taken as its speaker takes it, keeping the loudest sample played.
struct Engine {
    talking: Arc<AtomicBool>,
    loudest: Arc<Mutex<f32>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Engine {
    fn start(link: &Arc<phone::CallLink>) -> Self {
        let talking = Arc::new(AtomicBool::new(false));
        let loudest = Arc::new(Mutex::new(0f32));
        let stop = Arc::new(AtomicBool::new(false));
        let (speaking, playing, stopping, link) = (
            Arc::clone(&talking),
            Arc::clone(&loudest),
            Arc::clone(&stop),
            Arc::clone(link),
        );
        let thread = std::thread::spawn(move || {
            let mut next = std::time::Instant::now();
            let mut at = 0;
            while !stopping.load(Ordering::SeqCst) {
                link.input(voice(at, 480, speaking.load(Ordering::SeqCst)), phone::CALL_RATE);
                let out = link.output(480);
                let peak = out.iter().fold(0f32, |peak, s| peak.max(s.abs()));
                let mut loudest = playing.lock().unwrap();
                *loudest = loudest.max(peak);
                drop(loudest);
                at += 480;
                next += Duration::from_millis(10);
                std::thread::sleep(next.saturating_duration_since(std::time::Instant::now()));
            }
        });
        Self {
            talking,
            loudest,
            stop,
            thread: Some(thread),
        }
    }

    fn talk(&self, talking: bool) {
        self.talking.store(talking, Ordering::SeqCst);
    }

    fn loudest(&self) -> f32 {
        *self.loudest.lock().unwrap()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// MOB-241…MOB-248: a phone joins a board's call muted, beside a Mac app;
/// its talking reaches the Mac only once unmuted, over UDP; it hears the
/// Mac and sees his level; muted again it sends nothing; its voice prompt
/// shows in the roster; and Leave takes it out.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_joins_talks_hears_mutes_and_leaves() {
    let _turn = TALKING.lock().await;
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await;
    let (bob, mut bobs) = signed_in(&world, &server.url, "bob", BOB_TOKEN, &[&shop]).await;
    bob.calls().join(&shop.id).await.unwrap();

    let ears = Arc::new(PhoneEars::default());
    let machine = ears.connect(&server.url, &[&shop]).await;
    let link = ears.join(&machine, &shop.id);
    assert_eq!(link.project_id(), shop.id);
    let joined = ears.state(|s| s.phase == phone::CallPhase::In).await;
    assert!(joined.muted);
    assert_eq!(joined.slot, Some(1));
    let engine = Engine::start(&link);

    // Who's in, on the Mac and on the phone's own socket (MOB-247).
    let roster = app_roster(&mut bobs, &shop.id, |r| r.people.len() == 2).await;
    assert_eq!(people(&roster), ["bob/d-bob@0 on -", "octo/d-octo-phone@1 on -"]);
    let on_phone = || ears.rosters.lock().unwrap().last().cloned();
    waits_for(|| on_phone().is_some_and(|r| r.people.len() == 2), "the phone's roster").await;
    assert_eq!(people(&on_phone().unwrap()), people(&roster));

    // Muted, its talking goes nowhere (MOB-246).
    engine.talk(true);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(heard(&bob, 1), (0, 0));

    // Unmuted, the Mac hears it, and its audio goes over UDP (MOB-245).
    link.set_muted(false);
    ears.state(|s| !s.muted).await;
    hears(&bob, 1, 40, 40).await;
    waits_for(|| link.over_udp(), "the phone's audio over UDP").await;
    my_call(&bob, |c| c.is_some_and(|c| c.level(1) > 0.2)).await;

    // The Mac talks: the phone plays it, and shows his level (MOB-244).
    bob.calls().set_muted(false);
    my_call(&bob, |c| c.is_some_and(|c| !c.muted)).await;
    assert!(bob.calls().feed(&talking()));
    ears.state(|s| s.levels.iter().any(|l| l.slot == 0 && l.level > 0.2))
        .await;
    waits_for(|| engine.loudest() > 0.02, "the phone to play the Mac").await;

    // Muted again: what was on its way arrives, then nothing more reaches
    // the Mac.
    link.set_muted(true);
    ears.state(|s| s.muted).await;
    let deadline = tokio::time::Instant::now() + WAIT;
    let stopped = loop {
        let (before, _) = heard(&bob, 1);
        tokio::time::sleep(Duration::from_millis(500)).await;
        if heard(&bob, 1).0 == before {
            break before;
        }
        assert!(tokio::time::Instant::now() < deadline, "still hearing the muted phone");
    };
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(heard(&bob, 1).0, stopped);

    // A voice prompt on the phone shows in the roster, and goes (MOB-248).
    link.set_prompting(true);
    ears.state(|s| s.prompting).await;
    app_roster(&mut bobs, &shop.id, |r| {
        r.people.iter().any(|p| p.slot == 1 && p.prompting)
    })
    .await;
    link.set_prompting(false);
    app_roster(&mut bobs, &shop.id, |r| {
        r.people.len() == 2 && r.people.iter().all(|p| !p.prompting)
    })
    .await;

    // Leave: out at once, with nothing to say.
    link.leave();
    assert_eq!(ears.ended().await, None);
    app_roster(&mut bobs, &shop.id, |r| r.people.len() == 1).await;
    my_call(&bob, |c| c.is_some_and(|c| c.levels.iter().all(|(slot, _)| *slot != 1))).await;
    drop(engine);
}

/// MOB-242, MOB-243, MOB-240: the member's Mac joining takes the phone out,
/// which says so; an unknown project is refused in the server's words; and
/// a server from before calls has none to join.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_is_taken_out_refused_and_kept_out_where_there_are_no_calls() {
    let world = World::new(true);
    let server = world.serve();
    let shop = world.project(&server, "shop").await;
    let (laptop, _) = signed_in(&world, &server.url, "laptop", OCTO_TOKEN, &[&shop]).await;

    let ears = Arc::new(PhoneEars::default());
    let machine = ears.connect(&server.url, &[&shop]).await;
    let _link = ears.join(&machine, &shop.id);
    ears.state(|s| s.phase == phone::CallPhase::In).await;
    laptop.calls().join(&shop.id).await.unwrap();
    assert_eq!(ears.ended().await.as_deref(), Some(phone::OTHER_DEVICE));

    let refused = Arc::new(PhoneEars::default());
    let _link = refused.join(&machine, "no-such-project");
    assert_eq!(
        refused.ended().await.as_deref(),
        Some("Unknown project no-such-project")
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let before = hello_without_calls(listener, &server.url).await;
    let old = Arc::new(PhoneEars::default());
    let machine = old.connect(&before, &[&shop]).await;
    let Err(phone::MachineError::Call { message, .. }) =
        phone::CallLink::join(&machine, shop.id.clone(), Arc::clone(&old) as _)
    else {
        panic!("joined a call on a server without calls");
    };
    assert_eq!(message, nodus_remote::NO_CALLS);
}

/// The live recipe (T-96), run by hand: `cargo test -p nodus-server --test
/// call live_server_for_apps -- --ignored --nocapture`. The server on
/// `127.0.0.1:$NODUS_LIVE_PORT` (7463 by default) with two boards, `shop`
/// and `kiosk`, and on the next port a front whose hello leaves `calls` out.
/// It prints both addresses and Alice's and Bob's device tokens, for the
/// apps' driver `connect`, and stops when `<world>/stop` appears, or after
/// 30 minutes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "the live recipe: run by hand, for the app to connect to"]
async fn live_server_for_apps() {
    let world = World::new(true);
    let port: u16 = std::env::var("NODUS_LIVE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(7463);
    let server = world.serve_on(&format!("127.0.0.1:{port}"));
    let shop = world.project(&server, "shop").await;
    let kiosk = world.project(&server, "kiosk").await;
    let front = tokio::net::TcpListener::bind(("127.0.0.1", port + 1)).await.unwrap();
    let before = hello_without_calls(front, &server.url).await;
    let _ = writeln!(
        std::io::stdout().lock(),
        "LIVE url={} before={before} alice={ALICE_TOKEN} bob={BOB_TOKEN} shop={} kiosk={} world={}",
        server.url,
        shop.id,
        kiosk.id,
        world.root().display()
    );
    let stop = world.root().join("stop");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
    while !stop.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
