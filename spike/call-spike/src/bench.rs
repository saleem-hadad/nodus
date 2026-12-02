//! The measurements that need the Mac's speakers and microphone: echo
//! (voice unit against a plain output and input), the device path's delay
//! (a click from the speaker back into the mic) and how much the voice unit
//! ducks other apps' audio.

use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::audio::{Ducking, Unit, VoiceOpts};
use crate::proto::now_us;

fn db(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return f64::NAN;
    }
    let energy = samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum::<f64>() / samples.len() as f64;
    10.0 * energy.max(1e-14).log10()
}

type Captured = Arc<Mutex<Vec<f32>>>;

fn capture_into(captured: &Captured) -> Box<dyn FnMut(&[f32]) + Send> {
    let captured = Arc::clone(captured);
    Box::new(move |s: &[f32]| captured.lock().unwrap().extend_from_slice(s))
}

fn play_from(samples: Arc<Vec<f32>>) -> Box<dyn FnMut(&mut [f32]) + Send> {
    let mut pos = 0usize;
    Box::new(move |out: &mut [f32]| {
        for o in out.iter_mut() {
            *o = samples.get(pos).copied().unwrap_or(0.0);
            pos += 1;
        }
    })
}

/// Plays `wav` (or silence) for `secs` and captures the microphone, through
/// the voice unit or through plain units. Prints the captured level and how
/// often the call's gate would have opened on it.
pub fn echo(
    wav: Option<&Path>,
    voice: bool,
    secs: f64,
    settle: f64,
    gate_db: f32,
    out: Option<&Path>,
) -> Result<(), String> {
    let total = (secs * 48_000.0) as usize;
    let playing: Vec<f32> = match wav {
        Some(path) => {
            let file = crate::wav::read(path)?;
            (0..total).map(|i| file[i % file.len()]).collect()
        }
        None => vec![0.0; total],
    };
    let reference_db = db(&playing);
    let reference = Arc::new(playing);
    let captured: Captured = Arc::default();
    let units: Vec<Unit> = if voice {
        vec![Unit::voice(
            &VoiceOpts::default(),
            capture_into(&captured),
            play_from(Arc::clone(&reference)),
        )?]
    } else {
        vec![
            Unit::plain_input(capture_into(&captured))?,
            Unit::plain_output(play_from(Arc::clone(&reference)))?,
        ]
    };
    thread::sleep(Duration::from_secs_f64(secs));
    drop(units);
    let captured = captured.lock().unwrap().clone();
    let skip = ((settle * 48_000.0) as usize).min(captured.len());
    let frames: Vec<f64> = captured[skip..].chunks_exact(960).map(db).collect();
    let open = frames.iter().filter(|d| **d > f64::from(gate_db)).count();
    let mut sorted = frames.clone();
    sorted.sort_by(f64::total_cmp);
    let pct = |p: usize| {
        sorted
            .get((sorted.len() * p / 100).min(sorted.len().saturating_sub(1)))
            .copied()
            .unwrap_or(f64::NAN)
    };
    println!(
        "echo {} {}: played {:.1} dBFS; captured {:.1} dBFS overall, {:.1} dBFS after {settle} s; \
         20 ms frames p50 {:.1} p90 {:.1} p99 {:.1} max {:.1} dBFS; gate ({gate_db} dBFS) open on {open}/{} frames",
        if voice { "voice-unit" } else { "plain" },
        if wav.is_some() { "speech" } else { "silence" },
        reference_db,
        db(&captured),
        db(&captured[skip..]),
        pct(50),
        pct(90),
        pct(99),
        sorted.last().copied().unwrap_or(f64::NAN),
        frames.len(),
    );
    println!(
        "  captured {} samples, {} of them non-zero",
        captured.len(),
        captured.iter().filter(|s| **s != 0.0).count()
    );
    if wav.is_some() {
        println!("  {}", against_reference(&reference, &captured, skip, gate_db));
    }
    if let Some(out) = out {
        crate::wav::write(out, &captured)?;
    }
    Ok(())
}

/// What in the capture is the played speech coming back, rather than the
/// room: the lag (0–300 ms) where capture and reference correlate best, and
/// the capture's level while the far end talks against its level in the far
/// end's pauses. Echo shows as a high correlation and a level that rises
/// with the far end's speech; room noise does neither.
fn against_reference(reference: &[f32], captured: &[f32], skip: usize, gate_db: f32) -> String {
    // 8 kHz copies (means of 6) for the lag search.
    let decimate = |x: &[f32]| -> Vec<f64> {
        x.chunks_exact(6)
            .map(|c| f64::from(c.iter().sum::<f32>()) / 6.0)
            .collect()
    };
    let (r8, c8) = (decimate(reference), decimate(captured));
    let n = r8.len().min(c8.len());
    let start = skip / 6;
    let mut best = (0usize, 0f64);
    for lag in 0..2400 {
        let (mut xy, mut xx, mut yy) = (0f64, 0f64, 0f64);
        for t in (start + lag)..n {
            let (x, y) = (c8[t], r8[t - lag]);
            xy += x * y;
            xx += x * x;
            yy += y * y;
        }
        let c = xy / (xx * yy).sqrt().max(1e-20);
        if c.abs() > best.1.abs() {
            best = (lag, c);
        }
    }
    let lag = best.0 * 6;
    let (mut talking, mut pauses) = (Vec::new(), Vec::new());
    let (mut open_talking, mut open_pauses) = (0, 0);
    let mut i = skip.max(lag);
    while i + 960 <= captured.len().min(reference.len() + lag) {
        let far = db(&reference[i - lag..i - lag + 960]);
        let near = &captured[i..i + 960];
        let open = db(near) > f64::from(gate_db);
        if far > -40.0 {
            talking.extend_from_slice(near);
            open_talking += usize::from(open);
        } else if far < -60.0 {
            pauses.extend_from_slice(near);
            open_pauses += usize::from(open);
        }
        i += 960;
    }
    format!(
        "against what was played: best lag {:.1} ms, correlation {:.3}; while the far end talks the capture is {:.1} dBFS \
         (gate open on {open_talking}/{} frames); in its pauses {:.1} dBFS (gate open on {open_pauses}/{} frames)",
        lag as f64 / 48.0,
        best.1,
        db(&talking),
        talking.len() / 960,
        db(&pauses),
        pauses.len() / 960,
    )
}

/// Clicks out of the speaker, found again in the microphone: the device
/// path's delay from handing a sample to the output callback to getting it
/// back in an input callback (output latency + air + input latency).
pub fn loopback(voice: bool, clicks: usize) -> Result<(), String> {
    const EVERY: usize = 48_000;
    const FIRST: usize = 48_000;
    let click: Vec<f32> = (0..96)
        .map(|i| 0.6 * (2.0 * std::f32::consts::PI * 2000.0 * i as f32 / 48_000.0).sin())
        .collect();
    let out_times: Arc<Mutex<Vec<u64>>> = Arc::default();
    let on_output = {
        let out_times = Arc::clone(&out_times);
        let click = click.clone();
        let mut pos = 0usize;
        Box::new(move |out: &mut [f32]| {
            let now = now_us();
            for (k, o) in out.iter_mut().enumerate() {
                let p = pos + k;
                *o = 0.0;
                if p >= FIRST && (p - FIRST) / EVERY < clicks {
                    let within = (p - FIRST) % EVERY;
                    if within < click.len() {
                        *o = click[within];
                        if within == 0 {
                            out_times.lock().unwrap().push(now + (k as u64 * 1_000_000 / 48_000));
                        }
                    }
                }
            }
            pos += out.len();
        })
    };
    // Each input callback: when it came and how many samples were in before it.
    let captured: Captured = Arc::default();
    let in_marks: Arc<Mutex<Vec<(usize, u64)>>> = Arc::default();
    let on_input = {
        let captured = Arc::clone(&captured);
        let in_marks = Arc::clone(&in_marks);
        Box::new(move |s: &[f32]| {
            let now = now_us();
            let mut c = captured.lock().unwrap();
            in_marks.lock().unwrap().push((c.len(), now));
            c.extend_from_slice(s);
        })
    };
    let secs = (FIRST + clicks * EVERY) as f64 / 48_000.0 + 1.0;
    let unit;
    let units: Vec<Unit> = if voice {
        unit = Unit::voice(
            &VoiceOpts {
                bypass: true,
                ducking: Ducking::Min,
            },
            on_input,
            on_output,
        )?;
        println!("voice unit reports latency {:.1} ms", unit.reported_latency() * 1000.0);
        vec![unit]
    } else {
        vec![Unit::plain_input(on_input)?, Unit::plain_output(on_output)?]
    };
    println!("{}", crate::audio::device_report());
    thread::sleep(Duration::from_secs_f64(secs));
    drop(units);
    let captured = captured.lock().unwrap().clone();
    let marks = in_marks.lock().unwrap().clone();
    let outs = out_times.lock().unwrap().clone();
    let floor = db(&captured[..(FIRST / 2).min(captured.len())]);
    let mut delays = Vec::new();
    for t_out in &outs {
        // The click, found by a matched filter in the half second after the
        // first input callback that came after it was handed out (a room
        // noise can't pass for it, nor can the click before or after).
        let Some(&(start, _)) = marks.iter().find(|(_, t)| *t >= *t_out) else {
            break;
        };
        let end = (start + EVERY / 2).min(captured.len().saturating_sub(click.len()));
        if end <= start {
            break;
        }
        let corr: Vec<f32> = (start..end)
            .map(|k| click.iter().zip(&captured[k..]).map(|(a, b)| a * b).sum::<f32>().abs())
            .collect();
        let Some((peak_at, peak)) = corr.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)) else {
            continue;
        };
        let mut sorted = corr.clone();
        sorted.sort_by(f32::total_cmp);
        if peak < 10.0 * sorted[sorted.len() / 2].max(1e-9) {
            continue;
        }
        let hit = start + peak_at;
        // The callback that delivered the hit: that's when the call would get it.
        let t_in = marks.iter().rev().find(|(s, _)| *s <= hit).unwrap().1 as i64;
        delays.push((t_in - *t_out as i64) as f64 / 1000.0);
    }
    let mut sorted = delays.clone();
    sorted.sort_by(f64::total_cmp);
    println!(
        "loopback {}: floor {floor:.1} dBFS; {} of {clicks} clicks found; speaker→mic delay ms {:?}; median {:.1} ms",
        if voice { "voice-unit (bypassed)" } else { "plain" },
        delays.len(),
        delays.iter().map(|d| (d * 10.0).round() / 10.0).collect::<Vec<_>>(),
        sorted.get(sorted.len() / 2).copied().unwrap_or(f64::NAN),
    );
    Ok(())
}

/// Another app plays `wav` (afplay); a plain input listens. The voice unit
/// runs in the middle third: the level drop is how much it ducks others.
pub fn duck(wav: &Path, ducking: Ducking) -> Result<(), String> {
    let captured: Captured = Arc::default();
    let marks: Arc<Mutex<Vec<(&'static str, usize)>>> = Arc::default();
    let input = Unit::plain_input(capture_into(&captured))?;
    let mut player = Command::new("afplay").arg(wav).spawn().map_err(|e| e.to_string())?;
    let mark = |name: &'static str| marks.lock().unwrap().push((name, captured.lock().unwrap().len()));
    thread::sleep(Duration::from_secs(4));
    mark("voice on");
    let voice = Unit::voice(
        &VoiceOpts { bypass: false, ducking },
        Box::new(|_: &[f32]| {}),
        Box::new(|o: &mut [f32]| o.fill(0.0)),
    )?;
    thread::sleep(Duration::from_secs(5));
    mark("voice off");
    drop(voice);
    thread::sleep(Duration::from_secs(4));
    mark("end");
    let _ = player.kill();
    drop(input);
    let captured = captured.lock().unwrap().clone();
    let marks = marks.lock().unwrap().clone();
    let (on, off, end) = (marks[0].1, marks[1].1, marks[2].1);
    let s = 48_000;
    let windows = [
        &captured[s..on.saturating_sub(s / 2)],
        &captured[on + s..off.saturating_sub(s / 2)],
        &captured[off + s..end.saturating_sub(s / 2)],
    ];
    let [before, during, after] = windows.map(db);
    println!(
        "duck ({ducking:?}): other app's audio at the mic {before:.1} dBFS before, {during:.1} with the voice unit running, {after:.1} after: ducked {:.1} dB",
        before - during
    );
    // With a 440 Hz tone playing, its own level (room noise left out).
    let [before, during, after] = windows.map(|w| tone_db(w, 440.0));
    println!(
        "  440 Hz alone: {before:.1} dBFS before, {during:.1} with the voice unit running, {after:.1} after: ducked {:.1} dB",
        before - during
    );
    Ok(())
}

/// The level of one frequency in `samples` (Goertzel), as the dBFS of a
/// sine that strong.
fn tone_db(samples: &[f32], hz: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * hz / 48_000.0;
    let (mut s1, mut s2) = (0f64, 0f64);
    for x in samples {
        let s0 = f64::from(*x) + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2;
    let amplitude = 2.0 * power.sqrt() / samples.len().max(1) as f64;
    // A sine of amplitude A has an RMS of A/√2.
    20.0 * (amplitude / std::f64::consts::SQRT_2).max(1e-7).log10()
}

/// Echo return loss enhancement from two `echo` captures of the same played
/// speech, one through plain units and one through the voice unit. The echo
/// in a capture is the part a linear filter (800 taps at 8 kHz, 100 ms, by default, around the echo
/// path's lag) can predict from what was played: the filter is fitted on
/// the first half and judged on the second, so room noise and talk, which
/// the played speech can't predict, don't count as echo. ERLE is the plain
/// capture's echo over the voice unit's, in dB.
pub fn erle(reference: &Path, plain: &Path, voice: &Path, settle: f64, taps: usize) -> Result<(), String> {
    let decimate = |x: &[f32]| -> Vec<f64> {
        x.chunks_exact(6)
            .map(|c| f64::from(c.iter().sum::<f32>()) / 6.0)
            .collect()
    };
    let file = crate::wav::read(reference)?;
    let plain = decimate(&crate::wav::read(plain)?);
    let voice = decimate(&crate::wav::read(voice)?);
    let n = plain.len().min(voice.len());
    let reference = decimate(&(0..n * 6).map(|i| file[i % file.len()]).collect::<Vec<_>>());
    let start = (settle * 8000.0) as usize;
    // The echo path's lag, from the plain capture (0–300 ms).
    let mut best = (0usize, 0f64);
    for lag in 0..2400 {
        let (mut xy, mut xx, mut yy) = (0f64, 0f64, 0f64);
        for t in (start + lag)..n {
            xy += plain[t] * reference[t - lag];
            xx += plain[t] * plain[t];
            yy += reference[t - lag] * reference[t - lag];
        }
        let c = xy / (xx * yy).sqrt().max(1e-20);
        if c.abs() > best.1.abs() {
            best = (lag, c);
        }
    }
    let taps = taps.max(8);
    let first_tap = best.0.saturating_sub(taps / 5);
    let mid = start + (n - start) / 2;
    // `shift` misaligns the reference on purpose (a null test: what the fit
    // "explains" then is the measurement's floor).
    let measure = |capture: &[f64], shift: usize| -> (f64, f64, bool) {
        // Taps k = 0..taps predict capture[t] from reference[t - first_tap - k].
        let lo = start + first_tap + taps;
        let x = |t: usize, k: usize| reference[(t - first_tap - k + shift) % n];
        let mut r = vec![0f64; taps];
        for (k, rk) in r.iter_mut().enumerate() {
            *rk = (lo..mid).map(|t| x(t, 0) * x(t, k)).sum();
        }
        let p: Vec<f64> = (0..taps)
            .map(|k| (lo..mid).map(|t| capture[t] * x(t, k)).sum())
            .collect();
        let mut a: Vec<Vec<f64>> = (0..taps)
            .map(|i| (0..taps).map(|j| r[i.abs_diff(j)]).collect())
            .collect();
        for (i, row) in a.iter_mut().enumerate() {
            row[i] += r[0] * 1e-4;
        }
        let h = cholesky_solve(a, p);
        let (mut energy, mut residual) = (0f64, 0f64);
        for t in mid..n {
            let predicted: f64 = (0..taps).map(|k| h[k] * x(t, k)).sum();
            energy += capture[t] * capture[t];
            residual += (capture[t] - predicted) * (capture[t] - predicted);
        }
        let count = (n - mid) as f64;
        let to_db = |e: f64| 10.0 * (e / count).max(1e-14).log10();
        // Explained energy comes out negative when there's nothing to
        // explain; its size is still how far off the fit can be.
        (to_db(energy), to_db((energy - residual).abs()), energy > residual)
    };
    let (plain_db, plain_echo, _) = measure(&plain, 0);
    let (voice_db, voice_echo, voice_found) = measure(&voice, 0);
    // Null tests: the reference 5, 7 and 11 s off. The largest "echo" they
    // find is the floor below which an echo can't be told from nothing.
    let floor = [40_000, 56_000, 88_000]
        .iter()
        .flat_map(|shift| [measure(&plain, *shift).1, measure(&voice, *shift).1])
        .fold(-140f64, f64::max);
    let voice_echo_text = if voice_found {
        format!("{voice_echo:.1} dBFS")
    } else {
        format!("none (the fit does worse than no fit, by {voice_echo:.1} dBFS)")
    };
    let erle = if voice_found && voice_echo > floor {
        format!("{:.1} dB", plain_echo - voice_echo)
    } else {
        format!("at least {:.1} dB (no echo above the floor)", plain_echo - floor)
    };
    println!(
        "erle: echo path lag {:.1} ms (correlation {:.3}); plain capture {plain_db:.1} dBFS of which echo {plain_echo:.1} dBFS; \
         voice unit capture {voice_db:.1} dBFS of which echo {voice_echo_text}; detection floor (null tests) {floor:.1} dBFS; ERLE {erle}",
        best.0 as f64 / 8.0,
        best.1,
    );
    Ok(())
}

/// Solves a symmetric positive definite system.
fn cholesky_solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Vec<f64> {
    let n = b.len();
    for j in 0..n {
        let d = (a[j][j] - (0..j).map(|k| a[j][k] * a[j][k]).sum::<f64>())
            .max(1e-30)
            .sqrt();
        a[j][j] = d;
        for i in j + 1..n {
            let s = a[i][j] - (0..j).map(|k| a[i][k] * a[j][k]).sum::<f64>();
            a[i][j] = s / d;
        }
    }
    for i in 0..n {
        b[i] = (b[i] - (0..i).map(|k| a[i][k] * b[k]).sum::<f64>()) / a[i][i];
    }
    for i in (0..n).rev() {
        b[i] = (b[i] - (i + 1..n).map(|k| a[k][i] * b[k]).sum::<f64>()) / a[i][i];
    }
    b
}
