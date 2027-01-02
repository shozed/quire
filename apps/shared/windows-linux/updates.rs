//! What updating does in the same way on Windows and on Linux.

use super::*;

pub(super) fn last() -> Option<SystemTime> {
    let seconds = fs::read_to_string(quire_core::system::home()?.join(LAST))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

pub(super) fn remember_look() {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    if let Some(home) = quire_core::system::home() {
        let written = fs::create_dir_all(&home)
            .and_then(|()| fs::write(home.join(LAST), now.as_secs().to_string()));
        if let Err(error) = written {
            eprintln!("could not remember when updates were looked for: {error}");
        }
    }
}

pub(super) fn set(doing: Doing, cx: &mut AsyncApp) {
    cx.update(|cx| {
        cx.global_mut::<Updates>().doing = doing;
        cx.refresh_windows();
    });
}

pub(super) async fn fail(title: &str, error: String, asked: bool, cx: &mut AsyncApp) {
    if !asked {
        // The next look may go better.
        eprintln!("{title} {error}");
        return;
    }
    let window = cx.update(|cx| cx.active_window().or_else(|| cx.windows().first().copied()));
    if let Some(window) = window {
        ask::tell(Trouble::new(title, error), window, cx).await;
    }
}

/// Puts what is there in the place of this Quire, unless that has been done.
pub(super) fn install(cx: &mut App) -> io::Result<()> {
    let updates = cx.global_mut::<Updates>();
    if let Some((_, new)) = &mut updates.ready
        && let Some(from) = new.clone()
    {
        put(&from, &updates.own)?;
        *new = None;
        if let Some(folder) = from.parent() {
            fs::remove_dir_all(folder).ok();
        }
    }
    Ok(())
}

pub(super) fn numbers(version: &str) -> Option<Vec<u32>> {
    let parts = version.trim_start_matches('v').split('.');
    let mut numbers: Vec<u32> = parts.map(|part| part.parse().ok()).collect::<Option<_>>()?;
    // 27.1 is the same as 27.1.0.
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some(numbers)
}

/// What is new, short enough for a dialog, and without the marks of Markdown at the start of a line.
pub(super) fn brief(notes: &str) -> String {
    const LINES: usize = 12;
    const LETTERS: usize = 120;
    let mut lines: Vec<String> = notes
        .lines()
        .map(|line| {
            let line = line.trim_end();
            let line = match line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                Some(point) => format!("• {point}"),
                None => line.trim_start_matches('#').trim_start().to_owned(),
            };
            match line.char_indices().nth(LETTERS) {
                Some((end, _)) => format!("{}…", &line[..end]),
                None => line,
            }
        })
        .collect();
    if lines.len() > LINES {
        lines.truncate(LINES);
        lines.push("…".into());
    }
    lines.join("\n")
}

pub(super) fn is_signed(file: &[u8], signature: &str, key: &str) -> bool {
    let check = || {
        let key = VerifyingKey::from_bytes(&bytes(key)?.try_into().ok()?).ok()?;
        let signature = Signature::from_bytes(&bytes(signature)?.try_into().ok()?);
        key.verify_strict(file, &signature).ok()
    };
    check().is_some()
}

/// What Base64 stands for.
pub(super) fn bytes(text: &str) -> Option<Vec<u8>> {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut all = Vec::new();
    let (mut held, mut bits) = (0_u32, 0);
    for letter in text.trim().trim_end_matches('=').bytes() {
        let place = LETTERS.iter().position(|other| *other == letter)?;
        held = held << 6 | place as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            all.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;

    #[test]
    fn a_look_is_due_after_a_day() {
        let now = SystemTime::now();
        assert!(is_due(None, now));
        assert!(is_due(Some(now - DAY), now));
        assert!(!is_due(Some(now - HOUR), now));
        assert!(!is_due(Some(now), now));
        // The clock was wrong then, or is now.
        assert!(is_due(Some(now + HOUR), now));
    }

    #[test]
    fn only_what_is_signed_with_the_key_is_taken() {
        assert_eq!(bytes("UXVpcmU="), Some(b"Quire".to_vec()));
        assert_eq!(bytes("+/+/\n"), Some(vec![0xfb, 0xff, 0xbf]));
        assert_eq!(bytes("no key"), None);
        assert_eq!(bytes(KEY).map(|key| key.len()), Some(32));

        let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let base = |all: &[u8]| {
            let mut text = String::new();
            for part in all.chunks(3) {
                let held = part
                    .iter()
                    .fold(0_u32, |held, byte| held << 8 | u32::from(*byte))
                    << (8 * (3 - part.len()));
                for place in 0..=part.len() {
                    text.push(char::from(
                        letters[(held >> (18 - 6 * place)) as usize & 63],
                    ));
                }
            }
            text
        };
        let own = SigningKey::from_bytes(&[7; 32]);
        let key = base(own.verifying_key().as_bytes());
        let signature = base(&own.sign(b"a new Quire").to_bytes());
        assert!(is_signed(b"a new Quire", &signature, &key));
        assert!(!is_signed(b"another Quire", &signature, &key));
        assert!(!is_signed(b"a new Quire", &signature, KEY));
        assert!(!is_signed(b"a new Quire", "", &key));
    }

    #[test]
    fn what_is_new_fits_a_dialog() {
        assert_eq!(
            brief("## New\n- Tabs\n* Pages\nall"),
            "New\n• Tabs\n• Pages\nall"
        );
        assert_eq!(brief(&"a\n".repeat(30)).lines().count(), 13);
        assert_eq!(brief(&"é".repeat(300)).chars().count(), 121);
    }
}
