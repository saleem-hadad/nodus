//! Speaking a prompt on a Mac, by hand: the real microphone through the
//! shared voice unit, and xAI writing it down (VOICE-020…VOICE-023,
//! VOICE-011…VOICE-019), once on its own and once during a call
//! (VOICE-046, VOICE-047). Only when asked, with your key in `XAI_API_KEY`:
//!
//! ```sh
//! read -rs XAI_API_KEY && export XAI_API_KEY
//! cargo test -p nodus-voice --test speak -- --ignored --nocapture
//! ```
//!
//! Say a sentence each time it says to. Speech played out of the speakers
//! won't do: the voice unit takes it back out of the microphone.
#![cfg(target_os = "macos")]
#![allow(clippy::print_stderr)] // A manual check says what it found.

use std::time::Duration;

use nodus_domain::TranscribeResult;
use nodus_domain::js::trim;
use nodus_voice::Recording;
use nodus_voice::call::Call;
use nodus_voice::stt;

async fn speak(key: &str, what: &str) -> TranscribeResult {
    eprintln!("\n{what}: speak now, for 5 seconds…");
    let recording = Recording::start().expect("the microphone opens");
    let mut loudest = 0.0f64;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        loudest = loudest.max(recording.levels().iter().copied().fold(0.0, f64::max));
    }
    let audio = recording.stop().await;
    eprintln!(
        "{} bytes recorded, loudest band {loudest:.2}; transcribing…",
        audio.bytes.len()
    );
    let client = reqwest::Client::new();
    let terms = vec!["Nodus".to_owned()];
    let result = stt::send(
        &client,
        stt::STT_URL,
        key,
        audio.bytes,
        &audio.mime_type,
        &terms,
        stt::TIMEOUT,
    )
    .await;
    eprintln!("xAI: {result:?}");
    result
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "uses the real microphone and xAI, with your key"]
async fn speak_a_prompt_with_and_without_a_call() {
    // Trimmed, as the app takes the shell's key (VOICE-001).
    let key = std::env::var("XAI_API_KEY").expect("XAI_API_KEY holds your xAI key");
    let key = trim(&key);
    eprintln!(
        "the key: {} characters, starting with \"xai-\": {}",
        key.chars().count(),
        key.starts_with("xai-")
    );
    let alone = speak(key, "1. A voice prompt, no call").await;

    let call = Call::start().expect("the call's audio starts");
    let during = speak(key, "2. A voice prompt during a call").await;
    eprintln!("the call meanwhile: {:?}", call.status());
    drop(call);

    for result in [alone, during] {
        assert!(matches!(result, TranscribeResult::Text { ref text } if !text.is_empty()));
    }
}
