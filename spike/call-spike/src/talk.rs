//! `talk`: one person in the call. The microphone goes through the voice
//! unit, an energy gate (speech only, 200 ms hangover) and a 20 ms Opus
//! encoder to the relay; what the relay forwards goes through a jitter
//! buffer per sender and the mixer to the same unit's output side.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::net::TcpStream;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use opus1::{Application, Bitrate, Channels, InbandFec, OpusEncoder, SampleRate};

use crate::jitter::{FRAME, JitterConfig, Mixer};
use crate::proto::{self, END, Payload, START, now_us};

pub struct TalkOpts {
    pub server: String,
    pub name: String,
    /// A 48 kHz mono WAV sent in place of the microphone (looped), paced by
    /// the device all the same.
    pub input: Option<PathBuf>,
    pub mute_output: bool,
    pub no_send: bool,
    /// No audio device: a 20 ms timer stands in for its clock.
    pub no_device: bool,
    pub jitter: JitterConfig,
    pub gate_db: f32,
    pub hangover_frames: u32,
    pub bitrate: u32,
    pub log: Option<PathBuf>,
    pub stall_every: Option<f64>,
    pub stall_for: f64,
    /// A small receive buffer (bytes), set before connecting so the window
    /// stays small: a stall then backs TCP up to the relay, as it would
    /// with more people talking or a longer stall.
    pub rcvbuf: Option<i32>,
    pub duration: Option<f64>,
}

#[cfg(not(target_os = "macos"))]
fn connect(server: &str, _rcvbuf: Option<i32>) -> std::io::Result<TcpStream> {
    TcpStream::connect(server)
}

#[cfg(target_os = "macos")]
fn connect(server: &str, rcvbuf: Option<i32>) -> std::io::Result<TcpStream> {
    use std::net::ToSocketAddrs;
    use std::os::fd::FromRawFd;
    let Some(rcvbuf) = rcvbuf else {
        return TcpStream::connect(server);
    };
    let addr = server
        .to_socket_addrs()?
        .find(std::net::SocketAddr::is_ipv4)
        .ok_or_else(|| std::io::Error::other("no IPv4 address"))?;
    let std::net::SocketAddr::V4(v4) = addr else {
        unreachable!()
    };
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let stream = TcpStream::from_raw_fd(fd);
        let size: libc::c_int = rcvbuf;
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            (&raw const size).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        );
        let sin = libc::sockaddr_in {
            sin_len: size_of::<libc::sockaddr_in>() as u8,
            sin_family: libc::AF_INET as libc::sa_family_t,
            sin_port: v4.port().to_be(),
            sin_addr: libc::in_addr {
                s_addr: u32::from(*v4.ip()).to_be(),
            },
            sin_zero: [0; 8],
        };
        if libc::connect(
            fd,
            (&raw const sin).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        ) != 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(stream)
    }
}

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_sigint(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

#[derive(Default)]
struct SendStats {
    frames: AtomicU64,
    open: AtomicU64,
    sent: AtomicU64,
    bytes: AtomicU64,
}

fn percentile(sorted: &[i64], p: usize) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[(sorted.len() * p / 100).min(sorted.len() - 1)] as f64 / 1000.0
}

pub fn talk(opts: TalkOpts) -> Result<(), String> {
    unsafe {
        libc::signal(libc::SIGINT, on_sigint as *const () as libc::sighandler_t);
    }
    let sender_id = (now_us() as u32) ^ (std::process::id() << 16);
    let stream = connect(&opts.server, opts.rcvbuf).map_err(|e| format!("connect {}: {e}", opts.server))?;
    stream.set_nodelay(true).ok();
    let writer = Arc::new(Mutex::new(stream.try_clone().map_err(|e| e.to_string())?));
    println!("connected to {} as {} ({sender_id:08x})", opts.server, opts.name);

    let log_tx: Option<Sender<String>> = match &opts.log {
        Some(path) => {
            let mut file = BufWriter::new(File::create(path).map_err(|e| e.to_string())?);
            let (tx, rx) = mpsc::channel::<String>();
            thread::spawn(move || {
                let _ = writeln!(file, "t_us,kind,sender,seq,a,b,c");
                for line in rx {
                    let _ = writeln!(file, "{line}");
                }
                let _ = file.flush();
            });
            Some(tx)
        }
        None => None,
    };
    let log = |tx: &Option<Sender<String>>, line: String| {
        if let Some(tx) = tx {
            let _ = tx.send(line);
        }
    };

    let mixer = Arc::new(Mutex::new(Mixer::new(opts.jitter, log_tx.clone())));

    // Hello now and every few seconds, so whoever joins later learns the name.
    {
        let writer = Arc::clone(&writer);
        let hello = proto::hello(sender_id, &opts.name);
        thread::spawn(move || {
            loop {
                if writer.lock().unwrap().write_all(&hello).is_err() {
                    break;
                }
                thread::sleep(Duration::from_secs(5));
            }
        });
    }

    // Reading the socket, with deliberate stalls when asked.
    {
        let mixer = Arc::clone(&mixer);
        let log_tx = log_tx.clone();
        let mut stream = stream;
        let (stall_every, stall_for) = (opts.stall_every, opts.stall_for);
        thread::spawn(move || {
            let started = Instant::now();
            let mut next_stall = stall_every.map(Duration::from_secs_f64);
            let mut buf = Vec::new();
            loop {
                if let Some(at) = next_stall
                    && started.elapsed() >= at
                {
                    log(&log_tx, format!("{},stall_start,,,,,", now_us()));
                    thread::sleep(Duration::from_secs_f64(stall_for));
                    log(&log_tx, format!("{},stall_end,,,,,", now_us()));
                    next_stall = Some(at + Duration::from_secs_f64(stall_every.unwrap()));
                }
                if proto::read_frame(&mut stream, &mut buf).is_err() {
                    println!("relay closed the connection");
                    STOP.store(true, Ordering::SeqCst);
                    break;
                }
                let arrive_us = now_us();
                match proto::parse(&buf) {
                    Some(Payload::Hello { sender, name }) => {
                        let mut mixer = mixer.lock().unwrap();
                        if !mixer.names.contains_key(&sender) {
                            println!("{name} is in the call");
                        }
                        mixer.names.insert(sender, name.to_string());
                    }
                    Some(Payload::Audio(frame)) => mixer.lock().unwrap().push(&frame, arrive_us),
                    None => {}
                }
            }
        });
    }

    // Gate and encode what the device captured.
    let send_stats: Arc<SendStats> = Arc::default();
    let (cap_tx, cap_rx) = mpsc::channel::<Vec<f32>>();
    {
        let writer = Arc::clone(&writer);
        let send_stats = Arc::clone(&send_stats);
        let log_tx = log_tx.clone();
        let file = match &opts.input {
            Some(path) => Some(crate::wav::read(path)?),
            None => None,
        };
        let (gate_db, hangover, bitrate, no_send) = (opts.gate_db, opts.hangover_frames, opts.bitrate, opts.no_send);
        thread::spawn(move || {
            let mut encoder = OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip).unwrap();
            encoder.set_bitrate(Bitrate::BitsPerSecond(NonZeroU32::new(bitrate).unwrap()));
            encoder.set_inband_fec(InbandFec::On);
            let _ = encoder.set_packet_loss_perc(10);
            let mut acc: Vec<f32> = Vec::with_capacity(FRAME * 4);
            let mut packet = vec![0u8; 1500];
            let mut pos = 0usize;
            let mut hang = 0u32;
            let mut was_open = false;
            let mut seq = 0u32;
            for chunk in cap_rx {
                acc.extend_from_slice(&chunk);
                while acc.len() >= FRAME {
                    let mut frame: Vec<f32> = acc.drain(..FRAME).collect();
                    if let Some(file) = &file {
                        for s in &mut frame {
                            *s = file[pos];
                            pos = (pos + 1) % file.len();
                        }
                    }
                    send_stats.frames.fetch_add(1, Ordering::Relaxed);
                    let energy = frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32;
                    let level_db = 10.0 * energy.max(1e-12).log10();
                    let speech = level_db > gate_db;
                    if speech {
                        hang = hangover;
                    }
                    if !(speech || hang > 0) || no_send {
                        was_open = false;
                        continue;
                    }
                    if !speech {
                        hang -= 1;
                    }
                    let last = !speech && hang == 0;
                    let flags = if was_open { 0 } else { START } | if last { END } else { 0 };
                    was_open = !last;
                    send_stats.open.fetch_add(1, Ordering::Relaxed);
                    let Ok(n) = encoder.encode(&frame, FRAME, &mut packet) else {
                        continue;
                    };
                    let send_us = now_us();
                    let bytes = proto::audio(flags, sender_id, seq, send_us, &packet[..n]);
                    log(
                        &log_tx,
                        format!("{send_us},send,{sender_id},{seq},{level_db:.1},{flags},{n}"),
                    );
                    seq += 1;
                    if writer.lock().unwrap().write_all(&bytes).is_err() {
                        STOP.store(true, Ordering::SeqCst);
                        return;
                    }
                    send_stats.sent.fetch_add(1, Ordering::Relaxed);
                    send_stats.bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                }
            }
        });
    }

    // The device: its input feeds the encoder, its output pulls the mix.
    let on_input = move |samples: &[f32]| {
        let _ = cap_tx.send(samples.to_vec());
    };
    let on_output = {
        let mixer = Arc::clone(&mixer);
        let mute = opts.mute_output;
        let mut frame = vec![0.0f32; FRAME];
        let mut pos = FRAME;
        move |out: &mut [f32]| {
            let mut i = 0;
            while i < out.len() {
                if pos >= FRAME {
                    mixer.lock().unwrap().next(now_us(), &mut frame);
                    pos = 0;
                }
                let n = (out.len() - i).min(FRAME - pos);
                out[i..i + n].copy_from_slice(&frame[pos..pos + n]);
                i += n;
                pos += n;
            }
            if mute {
                out.fill(0.0);
            }
        }
    };
    let _device = start_device(opts.no_device, Box::new(on_input), Box::new(on_output))?;

    let started = Instant::now();
    let mut last_print = Instant::now();
    while !STOP.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(100));
        if opts.duration.is_some_and(|d| started.elapsed().as_secs_f64() >= d) {
            break;
        }
        if last_print.elapsed() >= Duration::from_secs(10) {
            last_print = Instant::now();
            println!("{}", report(&mixer, &send_stats, started.elapsed(), false));
        }
    }
    println!("{}", report(&mixer, &send_stats, started.elapsed(), true));
    drop(_device);
    drop(log_tx);
    // Let the log thread flush what's queued.
    thread::sleep(Duration::from_millis(300));
    Ok(())
}

fn report(mixer: &Mutex<Mixer>, send: &SendStats, elapsed: Duration, last: bool) -> String {
    let minutes = elapsed.as_secs_f64() / 60.0;
    let frames = send.frames.load(Ordering::Relaxed).max(1);
    let mut out = format!(
        "[{:>5.0}s] you: mic open {:.0}% of the time, sent {} frames ({:.1} kbit/s while open)",
        elapsed.as_secs_f64(),
        100.0 * send.open.load(Ordering::Relaxed) as f64 / frames as f64,
        send.sent.load(Ordering::Relaxed),
        send.bytes.load(Ordering::Relaxed) as f64 * 8.0
            / (send.sent.load(Ordering::Relaxed).max(1) as f64 * 0.02)
            / 1000.0,
    );
    let mixer = mixer.lock().unwrap();
    for (sender, jitter) in &mixer.senders {
        let name = mixer
            .names
            .get(sender)
            .cloned()
            .unwrap_or_else(|| format!("{sender:08x}"));
        let c = jitter.counts;
        let mut net: Vec<i64> = jitter.net_all.clone();
        net.sort_unstable();
        let mut play: Vec<i64> = jitter.play_all.clone();
        play.sort_unstable();
        out.push_str(&format!(
            "\n         {name}: heard {} frames in {} spurts; gaps {} ({:.2}/min): plc {} fec {} skipped {} late {} underruns {}; \
             relay trip p50 {:.0} p95 {:.0} p99 {:.0} ms; send→play p50 {:.0} p95 {:.0} ms; buffer target {} ms",
            c.played,
            c.spurts,
            c.gaps,
            c.gaps as f64 / minutes.max(1e-9),
            c.plc,
            c.fec,
            c.skipped,
            c.late,
            c.underruns,
            percentile(&net, 50),
            percentile(&net, 95),
            percentile(&net, 99),
            percentile(&play, 50),
            percentile(&play, 95),
            jitter.target * 20,
        ));
    }
    if last {
        out.push_str("\n(relay trip and send→play compare two clocks: exact on one Mac, off by the clock offset between two Macs)");
    }
    out
}

/// Keeps the device running until dropped.
pub enum Device {
    #[cfg(target_os = "macos")]
    Unit(#[allow(dead_code)] crate::audio::Unit),
    Timer(Arc<AtomicBool>),
}

impl Drop for Device {
    fn drop(&mut self) {
        if let Self::Timer(stop) = self {
            stop.store(true, Ordering::SeqCst);
        }
    }
}

type OnInput = Box<dyn FnMut(&[f32]) + Send>;
type OnOutput = Box<dyn FnMut(&mut [f32]) + Send>;

fn start_device(no_device: bool, mut on_input: OnInput, mut on_output: OnOutput) -> Result<Device, String> {
    #[cfg(target_os = "macos")]
    if !no_device {
        let unit = crate::audio::Unit::voice(&crate::audio::VoiceOpts::default(), on_input, on_output)?;
        println!("voice unit running ({})", crate::audio::device_report());
        return Ok(Device::Unit(unit));
    }
    let _ = no_device;
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    thread::spawn(move || {
        let silence = vec![0.0f32; FRAME];
        let mut out = vec![0.0f32; FRAME];
        let tick = Duration::from_millis(20);
        let mut next = Instant::now() + tick;
        while !thread_stop.load(Ordering::SeqCst) {
            on_input(&silence);
            on_output(&mut out);
            let now = Instant::now();
            if next > now {
                thread::sleep(next - now);
            }
            next += tick;
        }
    });
    Ok(Device::Timer(stop))
}
