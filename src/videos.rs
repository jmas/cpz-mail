//! Video players and video files on a page.

/// The prefix used inside converted Markdown for a video reference.
pub const VIDEO_SCHEME: &str = "gh0st-video:";

/// Encodes a video URL so it survives Markdown and HTML attributes as one
/// token, then decoding it restores the exact address.
pub fn encode_video_ref(url: &str) -> String {
    let mut out = String::from(VIDEO_SCHEME);
    for b in url.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'.' | b'_' | b'~' | b':' | b'/' | b'?' | b'=' | b'+'
            )
        {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn decode_video_ref(raw: &str) -> Option<String> {
    let rest = raw.strip_prefix(VIDEO_SCHEME)?;
    let b = rest.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok()?;
            let v = u8::from_str_radix(hex, 16).ok()?;
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Extensions the Media app can play as a downloaded video.
pub fn is_direct_video(url: &str) -> bool {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    let ext = path.rsplit('.').next().unwrap_or("");
    matches!(ext, "mp4" | "m4v" | "webm" | "ogv" | "mov" | "mkv")
}

/// Recognizes YouTube and Vimeo embed URLs and returns their page URL and
/// a short name.
pub fn player_link(src: &str) -> Option<(String, String)> {
    let lower = src.to_ascii_lowercase();
    let after = |marker: &str| -> Option<String> {
        let i = lower.find(marker)? + marker.len();
        let rest = &src[i..];
        let end = rest.find(['/', '?', '#', '&']).unwrap_or(rest.len());
        let id = &rest[..end];
        if id.is_empty() || id.len() > 128 {
            None
        } else {
            Some(id.to_string())
        }
    };
    if lower.contains("youtube.com")
        || lower.contains("youtu.be")
        || lower.contains("youtube-nocookie.com")
    {
        let id = if lower.contains("/embed/") {
            after("/embed/")
        } else if lower.contains("/shorts/") {
            after("/shorts/")
        } else if lower.contains("youtu.be/") {
            after("youtu.be/")
        } else if lower.contains("watch?v=") {
            after("watch?v=")
        } else {
            None
        };
        if let Some(id) = id {
            return Some((
                format!("https://www.youtube.com/watch?v={id}"),
                "YouTube video".into(),
            ));
        }
        return None;
    }
    if lower.contains("vimeo.com") {
        let id = if lower.contains("/video/") {
            after("/video/")
        } else {
            after("vimeo.com/")
        };
        if let Some(id) = id
            && id.chars().all(|c| c.is_ascii_digit())
        {
            return Some((format!("https://vimeo.com/{id}"), "Vimeo video".into()));
        }
    }
    None
}

pub fn is_video_player_url(src: &str) -> bool {
    player_link(src).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_refs_round_trip_through_markdown() {
        let url = "https://example.com/watch?v=1&x=(2) #a";
        let enc = encode_video_ref(url);
        assert!(enc.starts_with(VIDEO_SCHEME));
        assert_eq!(decode_video_ref(&enc).as_deref(), Some(url));
        assert!(decode_video_ref("https://example.com/v.mp4").is_none());
    }
}
