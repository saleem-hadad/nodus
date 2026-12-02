//! `relay`: forwards each client's frames to all the others without looking
//! inside them, and `bulk`: the stand-in for board reloads competing with
//! the call on the same path.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::proto::{MAX_FRAME, now_us};

/// Frames a slow client may have waiting before the relay drops new ones for
/// it (about a second of three people talking).
const QUEUE: usize = 150;

struct Client {
    id: u64,
    out: SyncSender<Arc<Vec<u8>>>,
}

#[derive(Default)]
struct Counters {
    frames_in: AtomicU64,
    frames_out: AtomicU64,
    bytes_in: AtomicU64,
    dropped: AtomicU64,
}

pub fn relay(port: u16, bulk_port: Option<u16>) -> io::Result<()> {
    if let Some(bulk_port) = bulk_port {
        let listener = TcpListener::bind(("0.0.0.0", bulk_port))?;
        println!("bulk listening on :{bulk_port}");
        thread::spawn(move || bulk_server(&listener));
    }
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    println!("relay listening on :{port}");
    let clients: Arc<Mutex<Vec<Client>>> = Arc::default();
    let counters: Arc<Counters> = Arc::default();
    {
        let counters = Arc::clone(&counters);
        let clients = Arc::clone(&clients);
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_secs(60));
                println!(
                    "[{}] clients {} frames in {} out {} bytes in {} dropped {}",
                    now_us() / 1_000_000,
                    clients.lock().unwrap().len(),
                    counters.frames_in.load(Ordering::Relaxed),
                    counters.frames_out.load(Ordering::Relaxed),
                    counters.bytes_in.load(Ordering::Relaxed),
                    counters.dropped.load(Ordering::Relaxed),
                );
            }
        });
    }
    let mut next_id = 0u64;
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let _ = stream.set_nodelay(true);
        next_id += 1;
        let id = next_id;
        let peer = stream.peer_addr().map(|a| a.to_string()).unwrap_or_default();
        println!("client {id} connected from {peer}");
        let (tx, rx) = sync_channel::<Arc<Vec<u8>>>(QUEUE);
        clients.lock().unwrap().push(Client { id, out: tx });
        let mut writer = stream.try_clone()?;
        thread::spawn(move || {
            for frame in rx {
                if writer.write_all(&frame).is_err() {
                    break;
                }
            }
            let _ = writer.shutdown(Shutdown::Both);
        });
        let clients = Arc::clone(&clients);
        let counters = Arc::clone(&counters);
        thread::spawn(move || {
            let mut reader = stream;
            let mut len = [0u8; 4];
            loop {
                if reader.read_exact(&mut len).is_err() {
                    break;
                }
                let n = u32::from_be_bytes(len) as usize;
                if n > MAX_FRAME {
                    break;
                }
                let mut frame = vec![0u8; 4 + n];
                frame[..4].copy_from_slice(&len);
                if reader.read_exact(&mut frame[4..]).is_err() {
                    break;
                }
                counters.frames_in.fetch_add(1, Ordering::Relaxed);
                counters.bytes_in.fetch_add(frame.len() as u64, Ordering::Relaxed);
                let frame = Arc::new(frame);
                for other in clients.lock().unwrap().iter().filter(|c| c.id != id) {
                    match other.out.try_send(Arc::clone(&frame)) {
                        Ok(()) => counters.frames_out.fetch_add(1, Ordering::Relaxed),
                        Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                            counters.dropped.fetch_add(1, Ordering::Relaxed)
                        }
                    };
                }
            }
            // Dropping the sender ends the writer.
            clients.lock().unwrap().retain(|c| c.id != id);
            println!("client {id} left");
        });
    }
    Ok(())
}

/// Each request is a u32 byte count; the answer is that many bytes.
fn bulk_server(listener: &TcpListener) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        thread::spawn(move || {
            let chunk = vec![0x5au8; 64 * 1024];
            let mut want = [0u8; 4];
            while stream.read_exact(&mut want).is_ok() {
                let mut left = u32::from_be_bytes(want) as usize;
                while left > 0 {
                    let n = left.min(chunk.len());
                    if stream.write_all(&chunk[..n]).is_err() {
                        return;
                    }
                    left -= n;
                }
            }
        });
    }
}

/// Downloads `min..=max` bytes every `every`, logging how long each took.
pub fn bulk(server: &str, min: u32, max: u32, every: Duration) -> io::Result<()> {
    let mut stream = TcpStream::connect(server)?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut seed = now_us() as u32 | 1;
    loop {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let size = min + seed % (max - min + 1);
        let started = Instant::now();
        stream.write_all(&size.to_be_bytes())?;
        let mut left = size as usize;
        while left > 0 {
            let n = stream.read(&mut buf[..left.min(65536)])?;
            if n == 0 {
                return Ok(());
            }
            left -= n;
        }
        let took = started.elapsed();
        println!(
            "[{}] bulk down {:.2} MB in {:.2} s ({:.1} Mbit/s)",
            now_us() / 1_000_000,
            f64::from(size) / 1e6,
            took.as_secs_f64(),
            f64::from(size) * 8.0 / took.as_secs_f64() / 1e6,
        );
        thread::sleep(every.saturating_sub(took));
    }
}
