//! What a chat message carries along: pictures and files dropped or pasted
//! into a session's composer (spec 16 CHAT-063…CHAT-072). They're spec 07's
//! attachment kinds (an image saved in `captures/`, a file by its path),
//! written into the message as lines Claude reads, and read back from it for
//! the chat to show, so the transcript stays the only record.

use crate::{CaptureAttachment, FileAttachment, ImageAttachment};

/// The most a message carries (CHAT-066).
pub const MAX_ATTACHED: usize = 10;

/// The biggest picture attached, in bytes (CHAT-066): past it Claude
/// couldn't be shown it anyway.
pub const MAX_PICTURE_BYTES: u64 = 20 * 1024 * 1024;

/// The line the attachments' lines follow.
const HEAD: &str = "Attached:";
const IMAGE: &str = "- An image: ";
const FILE: &str = "- A file: ";

/// What attaching dropped files or a pasted picture came to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Attaching {
    pub attachments: Vec<CaptureAttachment>,
    /// The names of pictures left out for being over [`MAX_PICTURE_BYTES`].
    pub too_big: Vec<String>,
    /// For a server's session (18 SRV-253): the names of folders left out,
    /// which can't be uploaded.
    pub folders: Vec<String>,
    /// For a server's session: the names of files left out for being over
    /// what a server takes.
    pub too_big_to_send: Vec<String>,
}

/// A message's words with what's attached after them (CHAT-067): a blank
/// line, `Attached:`, then one line per image or file, its path in
/// backticks. Words alone with nothing attached; tabs and copied text,
/// which only the capture panel takes, aren't written.
pub fn attached_message(text: &str, attachments: &[CaptureAttachment]) -> String {
    let text = crate::js::trim(text);
    let lines: Vec<String> = attachments
        .iter()
        .filter_map(|a| match a {
            CaptureAttachment::Image(image) => Some(format!("{IMAGE}`{}`", image.path)),
            CaptureAttachment::File(file) => Some(format!("{FILE}`{}`", file.path)),
            CaptureAttachment::Tab(_) | CaptureAttachment::Text(_) => None,
        })
        .collect();
    if lines.is_empty() {
        return text.to_owned();
    }
    let block = format!("{HEAD}\n{}", lines.join("\n"));
    if text.is_empty() {
        block
    } else {
        format!("{text}\n\n{block}")
    }
}

/// [`attached_message`] read back: the words, and what's attached (images
/// with no thumbnail, files with their name and no size). A message without
/// the block at its end is all words.
pub fn split_attached(message: &str) -> (&str, Vec<CaptureAttachment>) {
    let message = message.trim_end();
    let Some(at) = message.rfind(HEAD) else {
        return (message, Vec::new());
    };
    let before = &message[..at];
    let starts_block = before.is_empty() || before.ends_with("\n\n");
    let Some(rest) = message[at + HEAD.len()..].strip_prefix('\n') else {
        return (message, Vec::new());
    };
    let items: Option<Vec<CaptureAttachment>> = rest.lines().map(item).collect();
    match items {
        Some(items) if starts_block && !items.is_empty() => (before.trim_end(), items),
        _ => (message, Vec::new()),
    }
}

/// One of the block's lines.
fn item(line: &str) -> Option<CaptureAttachment> {
    let path = |rest: &str| {
        rest.strip_prefix('`')
            .and_then(|r| r.strip_suffix('`'))
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
    };
    if let Some(path) = line.strip_prefix(IMAGE).and_then(path) {
        return Some(CaptureAttachment::Image(ImageAttachment {
            path,
            thumb: String::new(),
            copied: None,
        }));
    }
    let path = line.strip_prefix(FILE).and_then(path)?;
    Some(CaptureAttachment::File(FileAttachment {
        name: basename(&path).to_owned(),
        path,
        size: 0,
    }))
}

/// The images a message carries, by path: what typing it into Claude Code
/// pastes on its own first, so they reach Claude as pictures (CHAT-068).
pub fn attached_images(message: &str) -> Vec<String> {
    split_attached(message)
        .1
        .into_iter()
        .filter_map(|a| match a {
            CaptureAttachment::Image(image) => Some(image.path),
            _ => None,
        })
        .collect()
}

/// A user message as the chat shows it (CHAT-069): its words, and the
/// chips for what it carried. Claude Code marks each picture pasted into its
/// prompt `[Image #N]` in the words, and CHAT-005 adds `[N images]` after
/// them; with the block there, both go, the block naming the pictures.
/// Without it the text is as it was.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownMessage {
    pub words: String,
    pub attachments: Vec<CaptureAttachment>,
}

pub fn shown_message(text: &str) -> ShownMessage {
    let trimmed = text.trim_end();
    let (body, counted) = match trimmed.rsplit_once("\n\n") {
        Some((body, last)) if images_in_label(last) > 0 => (body, images_in_label(last)),
        _ => (trimmed, 0),
    };
    let body = without_placeholders(body);
    let (words, attachments) = split_attached(&body);
    if attachments.is_empty() {
        return ShownMessage {
            words: text.to_owned(),
            attachments,
        };
    }
    let listed = attachments
        .iter()
        .filter(|a| matches!(a, CaptureAttachment::Image(_)))
        .count();
    // A label for more pictures than the block names keeps the rest's count.
    let words = match counted.saturating_sub(listed) {
        0 => words.to_owned(),
        extra => {
            let label = if extra == 1 {
                "[1 image]".to_owned()
            } else {
                format!("[{extra} images]")
            };
            if words.is_empty() {
                label
            } else {
                format!("{words}\n\n{label}")
            }
        }
    };
    ShownMessage { words, attachments }
}

/// What a message carries, in words: `1 image, 2 files` (CHAT-071); empty
/// for nothing.
pub fn carried_words(attachments: &[CaptureAttachment]) -> String {
    let images = attachments
        .iter()
        .filter(|a| matches!(a, CaptureAttachment::Image(_)))
        .count();
    let count = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    [
        count(images, "image", "images"),
        count(attachments.len() - images, "file", "files"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// CHAT-069: what names a session after a message with the block (03
/// SESS-035's prompts): its words as shown, or what it carries when it has
/// none. None for a message without the block.
pub fn attached_summary(text: &str) -> Option<String> {
    let shown = shown_message(text);
    if shown.attachments.is_empty() {
        return None;
    }
    let words = crate::js::trim(&shown.words);
    Some(if words.is_empty() {
        carried_words(&shown.attachments)
    } else {
        words.to_owned()
    })
}

/// How many pictures CHAT-005's `[1 image]` / `[N images]` counts; 0 for
/// any other line.
fn images_in_label(line: &str) -> usize {
    let Some(inner) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) else {
        return 0;
    };
    let Some((n, word)) = inner.split_once(' ') else {
        return 0;
    };
    match (n.parse::<usize>(), word) {
        (Ok(1), "image") => 1,
        (Ok(n), "images") if n > 1 => n,
        _ => 0,
    }
}

/// The words without Claude Code's `[Image #N]` marks, each with a space
/// beside it.
fn without_placeholders(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("[Image #") {
        let after = &rest[at + "[Image #".len()..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || !after[digits..].starts_with(']') {
            out.push_str(&rest[..at + 1]);
            rest = &rest[at + 1..];
            continue;
        }
        let mut before = &rest[..at];
        let mut after = &after[digits + 1..];
        if before.ends_with(' ') {
            before = &before[..before.len() - 1];
        } else if after.starts_with(' ') {
            after = &after[1..];
        }
        out.push_str(before);
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The last part of a path, either separator.
fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(path: &str) -> CaptureAttachment {
        CaptureAttachment::Image(ImageAttachment {
            path: path.into(),
            thumb: "data:image/png;base64,AAAA".into(),
            copied: Some(true),
        })
    }

    fn file(path: &str) -> CaptureAttachment {
        CaptureAttachment::File(FileAttachment {
            path: path.into(),
            name: basename(path).into(),
            size: 48_213,
        })
    }

    /// As read back: no thumbnail, no size.
    fn read_image(path: &str) -> CaptureAttachment {
        CaptureAttachment::Image(ImageAttachment {
            path: path.into(),
            thumb: String::new(),
            copied: None,
        })
    }

    fn read_file(path: &str) -> CaptureAttachment {
        CaptureAttachment::File(FileAttachment {
            path: path.into(),
            name: basename(path).into(),
            size: 0,
        })
    }

    const SHOT: &str = "/Users/me/Library/Application Support/Nodus/captures/3f2a.png";

    /// CHAT-067
    #[test]
    fn chat_067_attachments_follow_the_words_as_lines_with_their_paths() {
        let message = attached_message(
            "  Fix the /login page  ",
            &[image(SHOT), file("/Users/me/Downloads/report.pdf")],
        );
        assert_eq!(
            message,
            format!(
                "Fix the /login page\n\nAttached:\n- An image: `{SHOT}`\n- A file: `/Users/me/Downloads/report.pdf`"
            )
        );
        // Nothing attached: the words alone. Nothing typed: the block alone.
        assert_eq!(attached_message("Fix it ", &[]), "Fix it");
        assert_eq!(attached_message("", &[file("/a.log")]), "Attached:\n- A file: `/a.log`");
        // The capture panel's tab and copied text aren't the composer's.
        let tab = CaptureAttachment::Tab(crate::TabAttachment {
            url: "https://example.com".into(),
            title: String::new(),
            app: "Safari".into(),
        });
        assert_eq!(attached_message("Hi", &[tab]), "Hi");
    }

    #[test]
    fn chat_067_a_message_reads_back_as_its_words_and_attachments() {
        let message = attached_message("Fix it\n\nplease", &[image(SHOT), file("/tmp/My Logs/a b.log")]);
        let (words, attached) = split_attached(&message);
        assert_eq!(words, "Fix it\n\nplease");
        assert_eq!(attached, vec![read_image(SHOT), read_file("/tmp/My Logs/a b.log")]);
        assert_eq!(split_attached("Attached:\n- A file: `/a`").0, "");
        // Words that only look like it stay words.
        for text in [
            "Attached:",
            "Attached:\n",
            "See what I Attached:\n- A file: `/a`",
            "Attached:\n- A file: `/a`\nand more",
            "Attached:\n- A file: /a",
            "Attached:\n- A file: ``",
        ] {
            assert_eq!(split_attached(text), (text.trim_end(), Vec::new()), "{text:?}");
        }
        // Windows paths keep their name.
        let (_, attached) = split_attached("Attached:\n- A file: `C:\\Users\\me\\notes.txt`");
        assert_eq!(attached, vec![read_file("C:\\Users\\me\\notes.txt")]);
    }

    /// CHAT-068
    #[test]
    fn chat_068_the_images_are_what_typing_pastes_first() {
        let message = attached_message("Look", &[file("/a.pdf"), image("/c/1.png"), image("/c/2.jpg")]);
        assert_eq!(attached_images(&message), vec!["/c/1.png", "/c/2.jpg"]);
        assert!(attached_images("Look at /c/1.png").is_empty());
    }

    /// CHAT-069: typed in, Claude Code marks the pasted pictures in the
    /// words and CHAT-005 counts them; queued or resumed, the words are as sent.
    #[test]
    fn chat_069_the_chat_shows_the_words_and_chips() {
        let sent = attached_message("Fix this", &[image(SHOT), file("/x/r.pdf")]);
        let want = ShownMessage {
            words: "Fix this".into(),
            attachments: vec![read_image(SHOT), read_file("/x/r.pdf")],
        };
        assert_eq!(shown_message(&sent), want);
        assert_eq!(shown_message(&format!("[Image #1] {sent}\n\n[1 image]")), want);
        assert_eq!(shown_message(&format!("{sent} [Image #1]\n\n[1 image]")), want);
        assert_eq!(shown_message(&format!("{sent}[Image #3]\n\n[1 image]")), want);
        // More pictures than the block names (one pasted in the terminal) keep a count.
        let two = shown_message(&format!("[Image #1] [Image #2] {sent}\n\n[2 images]"));
        assert_eq!(two.words, "Fix this\n\n[1 image]");
        // Only pictures, no words.
        let only = attached_message("", &[image(SHOT)]);
        assert_eq!(shown_message(&format!("[Image #1] {only}\n\n[1 image]")).words, "");
        // Without the block, as it always was.
        for text in [
            "custom views look off [Image #1]\n\n[1 image]",
            "Fix [Image #x] it",
            "plain",
        ] {
            assert_eq!(shown_message(text).words, text);
            assert!(shown_message(text).attachments.is_empty());
        }
    }

    /// CHAT-069, CHAT-071
    #[test]
    fn chat_069_a_message_with_attachments_is_named_by_its_words() {
        let sent = attached_message("Fix this", &[image(SHOT), file("/x/r.pdf"), file("/x/s.log")]);
        assert_eq!(
            attached_summary(&format!("[Image #1]{sent}")).as_deref(),
            Some("Fix this")
        );
        let only = attached_message("", &[image(SHOT), file("/x/r.pdf"), file("/x/s.log")]);
        assert_eq!(attached_summary(&only).as_deref(), Some("1 image, 2 files"));
        assert_eq!(attached_summary("Fix this"), None);
        assert_eq!(carried_words(&[image(SHOT), image(SHOT)]), "2 images");
        assert_eq!(carried_words(&[]), "");
    }

    #[test]
    fn placeholders_go_with_one_space() {
        assert_eq!(without_placeholders("[Image #1] [Image #2] Fix"), "Fix");
        assert_eq!(without_placeholders("Fix [Image #12]"), "Fix");
        assert_eq!(without_placeholders("a [Image #1] b"), "a b");
        assert_eq!(without_placeholders("[Image #] [Image #2x]"), "[Image #] [Image #2x]");
    }

    #[test]
    fn labels_count_pictures() {
        assert_eq!(images_in_label("[1 image]"), 1);
        assert_eq!(images_in_label("[3 images]"), 3);
        for not in ["[1 images]", "[2 image]", "[0 images]", "1 image", "[x images]"] {
            assert_eq!(images_in_label(not), 0, "{not}");
        }
    }
}
