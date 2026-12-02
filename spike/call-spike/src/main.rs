//! call-spike: T-93's throwaway test of a live call over TCP through the
//! server's tailnet. See README.md.

mod jitter;
mod proto;
mod relay;
mod talk;
mod wav;

#[cfg(target_os = "macos")]
mod audio;
#[cfg(target_os = "macos")]
mod bench;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

const USAGE: &str = "\
call-spike relay [--port 8700] [--bulk-port 8701]
call-spike talk --server HOST:8700 --name LOGIN [--input speech.wav] [--mute-output] [--no-send]
                [--no-device] [--jitter-ms 60] [--max-jitter-ms 300] [--jitter-pct 99] [--fixed-jitter]
                [--gate-db -45]
                [--hangover-ms 200] [--bitrate 32000] [--log events.csv] [--stall-every S --stall-for 2]
                [--rcvbuf BYTES] [--duration S]
call-spike bulk --server HOST:8701 [--min 1000000] [--max 2000000] [--every 3]
call-spike echo [--wav speech.wav] [--plain] [--secs 15] [--settle 2] [--gate-db -45] [--out captured.wav]
call-spike loopback [--plain] [--clicks 10]
call-spike duck --wav tone.wav [--default-ducking]
call-spike erle --wav speech.wav --plain plain-capture.wav --voice voice-capture.wav [--settle 2] [--taps 800]";

struct Args {
    flags: HashMap<String, String>,
}

impl Args {
    fn parse(rest: &[String]) -> Result<Self, String> {
        let mut flags = HashMap::new();
        let mut i = 0;
        while i < rest.len() {
            let Some(name) = rest[i].strip_prefix("--") else {
                return Err(format!("unexpected {}", rest[i]));
            };
            let value = match rest.get(i + 1) {
                Some(v) if !v.starts_with("--") => {
                    i += 1;
                    v.clone()
                }
                _ => String::new(),
            };
            flags.insert(name.to_string(), value);
            i += 1;
        }
        Ok(Self { flags })
    }

    fn has(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    fn str(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str).filter(|v| !v.is_empty())
    }

    fn num<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T, String> {
        match self.str(name) {
            Some(v) => v.parse().map_err(|_| format!("--{name}: bad number {v}")),
            None => Ok(default),
        }
    }

    fn opt_num<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>, String> {
        self.str(name)
            .map(|v| v.parse().map_err(|_| format!("--{name}: bad number {v}")))
            .transpose()
    }
}

fn run(argv: &[String]) -> Result<(), String> {
    let Some(command) = argv.first() else {
        return Err(USAGE.into());
    };
    let args = Args::parse(&argv[1..])?;
    match command.as_str() {
        "relay" => relay::relay(args.num("port", 8700)?, args.opt_num("bulk-port")?).map_err(|e| e.to_string()),
        "bulk" => relay::bulk(
            args.str("server").ok_or("--server is required")?,
            args.num("min", 1_000_000)?,
            args.num("max", 2_000_000)?,
            Duration::from_secs_f64(args.num("every", 3.0)?),
        )
        .map_err(|e| e.to_string()),
        "talk" => talk::talk(talk::TalkOpts {
            server: args.str("server").ok_or("--server is required")?.to_string(),
            name: args.str("name").ok_or("--name is required")?.to_string(),
            input: args.str("input").map(PathBuf::from),
            mute_output: args.has("mute-output"),
            no_send: args.has("no-send"),
            no_device: args.has("no-device"),
            jitter: jitter::JitterConfig {
                min_target: args.num::<u32>("jitter-ms", 60)?.div_ceil(20).max(1),
                max_target: args.num::<u32>("max-jitter-ms", 300)?.div_ceil(20).max(1),
                adaptive: !args.has("fixed-jitter"),
                percentile: args.num("jitter-pct", 99)?,
            },
            gate_db: args.num("gate-db", -45.0)?,
            hangover_frames: args.num::<u32>("hangover-ms", 200)?.div_ceil(20),
            bitrate: args.num("bitrate", 32_000)?,
            log: args.str("log").map(PathBuf::from),
            stall_every: args.opt_num("stall-every")?,
            stall_for: args.num("stall-for", 2.0)?,
            rcvbuf: args.opt_num("rcvbuf")?,
            duration: args.opt_num("duration")?,
        }),
        #[cfg(target_os = "macos")]
        "echo" => bench::echo(
            args.str("wav").map(std::path::Path::new),
            !args.has("plain"),
            args.num("secs", 15.0)?,
            args.num("settle", 2.0)?,
            args.num("gate-db", -45.0)?,
            args.str("out").map(std::path::Path::new),
        ),
        #[cfg(target_os = "macos")]
        "loopback" => bench::loopback(!args.has("plain"), args.num("clicks", 10)?),
        #[cfg(target_os = "macos")]
        "duck" => bench::duck(
            std::path::Path::new(args.str("wav").ok_or("--wav is required")?),
            if args.has("default-ducking") {
                audio::Ducking::Default
            } else {
                audio::Ducking::Min
            },
        ),
        #[cfg(target_os = "macos")]
        "erle" => bench::erle(
            std::path::Path::new(args.str("wav").ok_or("--wav is required")?),
            std::path::Path::new(args.str("plain").ok_or("--plain is required")?),
            std::path::Path::new(args.str("voice").ok_or("--voice is required")?),
            args.num("settle", 2.0)?,
            args.num("taps", 800)?,
        ),
        _ => Err(USAGE.into()),
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Err(err) = run(&argv) {
        eprintln!("{err}");
        std::process::exit(2);
    }
}
