//! The listener any board machine runs (MOB-030): a test core behind a
//! fake gate, reached with nodus-wire's client as an app reaches a server.

use std::net::SocketAddr;

use nodus_core::{EnvSource, Nodus, NodusConfig};
use nodus_domain::BoardSnapshot;
use nodus_server::listener::{Admit, BoardMachine, Door, Gate, listen};
use nodus_wire::client::{Client, ConnectError, hello};
use nodus_wire::{Hello, MachineKind, PROTOCOL, Request};

/// The token the fake gate lets in.
const TOKEN: &str = "a-paired-phones-token";
/// A token it keeps, but turns away at every door, as a Mac does a good
/// token from another Tailscale user (MOB-034).
const TURNED_AWAY: &str = "a-token-from-someone-else";

/// Keeps two tokens' hashes, so it proves both (SRV-030), and lets one in.
struct FakeGate;

impl Gate for FakeGate {
    type Who = ();

    fn hello(&self) -> Hello {
        Hello {
            name: "Test machine".into(),
            kind: MachineKind::Server,
            version: nodus_core::VERSION.into(),
            protocol: PROTOCOL,
            needs_setup: false,
            features: Vec::new(),
            calls: false,
        }
    }

    fn prove(&self, nonce: &str, hint: &str) -> Option<String> {
        [TOKEN, TURNED_AWAY]
            .map(nodus_wire::secret_hash)
            .into_iter()
            .find(|hash| nodus_wire::hint(hash) == hint)
            .map(|hash| nodus_wire::proof(&hash, nonce))
    }

    fn admit(&self, token: &str, _peer: SocketAddr, _door: Door) -> impl Future<Output = Admit<()>> + Send {
        std::future::ready(match token {
            TOKEN => Admit::In(()),
            TURNED_AWAY => Admit::Forbidden,
            _ => Admit::Unknown,
        })
    }
}

#[tokio::test]
async fn a_machine_behind_a_gate_of_its_own_loads_a_board() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("userData");
    let core = Nodus::start(NodusConfig {
        env: EnvSource::Given(nodus_platform::Env::from_process()),
        home: dir.path().join("home"),
        ..NodusConfig::new(&data, tokio::runtime::Handle::current())
    })
    .unwrap();
    let folder = dir.path().join("shop");
    std::fs::create_dir_all(&folder).unwrap();
    let (project, _) = core
        .projects()
        .add_project(folder.to_str().unwrap(), Some("Shop"))
        .unwrap();

    let machine = BoardMachine::new(core.clone(), FakeGate, &data, dir.path().join("uploads"));
    let listening = listen(&machine, "127.0.0.1:0".parse().unwrap()).await.unwrap();
    let url = format!("http://{}", listening.address());

    assert_eq!(hello(&url).await.unwrap().name, "Test machine");
    // Only who the gate lets in.
    for (token, status) in [("a-token-it-never-gave", 401), (TURNED_AWAY, 403)] {
        let refused = Client::connect(&url, token).await.err();
        assert!(
            matches!(refused, Some(ConnectError::Refused(got)) if got == status),
            "{token}: {refused:?}"
        );
    }

    let (client, _events) = Client::connect(&url, TOKEN).await.unwrap();
    let board: BoardSnapshot = client
        .call_as(&Request::BoardLoad {
            project_id: project.id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(board.project.id, project.id);
    assert_eq!(board.project.name, "Shop");

    client.close();
    drop(listening);
    core.shutdown();
}
