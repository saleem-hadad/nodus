# call-spike (T-93, throwaway)

Is a live call over TCP through the hosted server's tailnet good enough?
This answers that before anything gets built. It isn't part of the app or
the workspace (it's a workspace of its own), and the pull request that holds
it is never merged. The results are in that pull request's description.

## Build

```sh
cargo build --release --manifest-path spike/call-spike/Cargo.toml
# the relay for the droplet (x86_64 Linux, static):
rustup target add x86_64-unknown-linux-musl
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --release --target x86_64-unknown-linux-musl --manifest-path spike/call-spike/Cargo.toml
```

## Pieces

- `call-spike relay --port 8700 [--bulk-port 8701]`: length-prefixed frames
  over TCP; each client's frames go to every other client untouched. A
  client that falls 150 frames behind loses new ones. `--bulk-port` serves
  N bytes on request (the stand-in for board reloads).
- `call-spike talk --server nodus:8700 --name <login>`: the app's
  VoiceProcessingIO unit (copied from crates/nodus-voice/src/capture/mac.rs)
  with its output side playing the call; an energy gate (-45 dBFS, 200 ms
  hangover) so only speech is sent; 20 ms Opus frames (32 kbit/s, VoIP,
  in-band FEC) tagged with sender, sequence number and send time; one
  jitter buffer per sender; the senders mixed and soft-clipped. Prints how
  it's going every 10 s and a summary on Ctrl-C.
  The jitter buffer starts a talk spurt when its first frame is due: send
  time + the fastest delay of the last 10 s (which takes in the two Macs'
  clock offset) + a target that starts at 60 ms and adapts at spurt starts
  to the 99th percentile of the delay spread (capped at 300 ms). A missing
  frame is rebuilt from the next one's FEC if that's here, concealed (PLC)
  if not; a backlog more than 200 ms past the target is dropped so playback
  jumps back to live.
  Test flags: `--input speech.wav` sends a file in place of the mic (still
  paced by the device), `--mute-output`, `--no-device` (a 20 ms timer
  instead of Core Audio), `--log events.csv`, `--stall-every S --stall-for
  2` (stop reading the socket), `--rcvbuf BYTES` (a small receive buffer,
  so a stall backs TCP up to the relay), `--duration S`.
- `call-spike bulk --server nodus:8701`: downloads 1–2 MB every 3 s.
- `call-spike echo [--wav speech.wav] [--plain] [--out capture.wav]`: plays
  speech out of the speakers through the voice unit (or a plain output
  unit) and records what the mic captures (through the voice unit, or a
  plain HAL input); prints levels, the gate's opens, and how the capture
  lines up with what was played.
- `call-spike erle --wav speech.wav --plain plain.wav --voice voice.wav
  [--taps 800]`: echo return loss enhancement from two `echo` captures. The
  echo in a capture is what a linear filter can predict from the played
  speech, fitted on the first half and judged on the second, so room noise
  doesn't count; null tests against misaligned speech give the floor.
- `call-spike loopback [--plain]`: clicks from the speaker back into the
  mic (matched filter), for the device path's delay (the voice unit
  bypassed so it doesn't cancel the click).
- `call-spike duck --wav tone.wav [--default-ducking]`: another app
  (afplay) plays; a plain input listens while the voice unit runs in the
  middle; the level drop (broadband, and of a 440 Hz tone alone) is the
  ducking.
- `analyze.py events.csv`: delay percentiles, gaps per minute (and by
  length), natural stalls, catch-up after deliberate stalls, and a what-if
  table of gaps per minute for fixed playout delays.

## Test speech

```sh
say -v Samantha -r 175 -f text.txt -o speech.aiff
afconvert -f WAVE -d LEF32@48000 -c 1 speech.aiff speech.wav
```

## A call with a teammate

Both on the nodus tailnet (`tailscale ping nodus` answers), in different
rooms, on MacBook speakers (no headphones), volume at a normal level:

```sh
./call-spike talk --server nodus:8700 --name <your-login> --log call.csv
```

The terminal asks for the microphone the first time (allow it). If it never
asks and "mic open" stays at 0% while you talk, turn the terminal on in
System Settings → Privacy & Security → Microphone and start again. Ctrl-C
ends the call and prints a summary. The relay trip it prints is off by the
two Macs' clock offset; gaps per minute are exact.
