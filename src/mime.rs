//! Reading and writing mail messages: headers, encoded words, addresses,
//! multipart bodies, attachments and text or quoted-printable transfers.

use std::sync::atomic::{AtomicU64, Ordering};

const MAX_DEPTH: usize = 16;
const MAX_PARTS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    SevenBit,
    EightBit,
    Binary,
    QuotedPrintable,
    Base64,
}

impl Encoding {
    fn parse(s: &str) -> Encoding {
        match s.trim().to_ascii_lowercase().as_str() {
            "base64" => Encoding::Base64,
            "quoted-printable" => Encoding::QuotedPrintable,
            "8bit" => Encoding::EightBit,
            "binary" => Encoding::Binary,
            _ => Encoding::SevenBit,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub size: usize,
    pub start: usize,
    pub len: usize,
    pub encoding: Encoding,
    pub inline: bool,
    pub cid: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Parsed {
    pub subject: String,
    pub from: String,
    pub reply_to: String,
    pub to: String,
    pub cc: String,
    pub date: String,
    pub message_id: String,
    pub in_reply_to: String,
    pub references: String,
    pub text: Option<String>,
    pub html: Option<String>,
    pub attachments: Vec<Attachment>,
}

/// Parses a whole message, recording where each attachment's encoded body
/// sits in `raw` so it can be decoded later from the cached file.
pub fn parse(raw: &[u8]) -> Parsed {
    let (head, _, _) = split_headers(raw);
    let headers = parse_headers(head);
    let mut out = Parsed {
        subject: decode_encoded_words(header(&headers, "subject").unwrap_or("")),
        from: format_address_header(header(&headers, "from").unwrap_or("")),
        reply_to: format_address_header(header(&headers, "reply-to").unwrap_or("")),
        to: format_address_header(header(&headers, "to").unwrap_or("")),
        cc: format_address_header(header(&headers, "cc").unwrap_or("")),
        date: decode_encoded_words(header(&headers, "date").unwrap_or("")),
        message_id: header(&headers, "message-id")
            .unwrap_or("")
            .trim()
            .to_string(),
        in_reply_to: header(&headers, "in-reply-to")
            .unwrap_or("")
            .trim()
            .to_string(),
        references: header(&headers, "references")
            .unwrap_or("")
            .trim()
            .to_string(),
        ..Parsed::default()
    };
    let mut parts = 0usize;
    parse_entity(raw, 0, 0, &mut out, &mut parts);
    out
}

/// Parses only the headers of a raw message, for a fallback list row.
pub fn parse_head(raw: &[u8]) -> Parsed {
    let (head, _, _) = split_headers(raw);
    let headers = parse_headers(head);
    Parsed {
        subject: decode_encoded_words(header(&headers, "subject").unwrap_or("")),
        from: format_address_header(header(&headers, "from").unwrap_or("")),
        reply_to: format_address_header(header(&headers, "reply-to").unwrap_or("")),
        to: format_address_header(header(&headers, "to").unwrap_or("")),
        cc: format_address_header(header(&headers, "cc").unwrap_or("")),
        date: decode_encoded_words(header(&headers, "date").unwrap_or("")),
        message_id: header(&headers, "message-id")
            .unwrap_or("")
            .trim()
            .to_string(),
        in_reply_to: header(&headers, "in-reply-to")
            .unwrap_or("")
            .trim()
            .to_string(),
        references: header(&headers, "references")
            .unwrap_or("")
            .trim()
            .to_string(),
        ..Parsed::default()
    }
}

pub fn extract_attachment(raw: &[u8], att: &Attachment) -> Vec<u8> {
    let end = att.start.saturating_add(att.len).min(raw.len());
    let start = att.start.min(end);
    decode_transfer(&raw[start..end], att.encoding)
}

fn split_headers(raw: &[u8]) -> (&[u8], &[u8], usize) {
    if let Some(i) = find_bytes(raw, b"\r\n\r\n") {
        return (&raw[..i], &raw[i + 4..], i + 4);
    }
    if let Some(i) = find_bytes(raw, b"\n\n") {
        return (&raw[..i], &raw[i + 2..], i + 2);
    }
    if raw.starts_with(b"\r\n") {
        return (&[], &raw[2..], 2);
    }
    if raw.starts_with(b"\n") {
        return (&[], &raw[1..], 1);
    }
    // A part with no blank line: text with no headers is the body.
    (&[], raw, 0)
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn parse_headers(head: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(head);
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some((_, v)) = out.last_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            out.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    out
}

fn header<'a>(headers: &'a [(String, String)], key: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn parse_entity(raw: &[u8], base: usize, depth: usize, out: &mut Parsed, parts: &mut usize) {
    if depth > MAX_DEPTH || *parts > MAX_PARTS {
        return;
    }
    *parts += 1;
    let (head, body, body_off) = split_headers(raw);
    let headers = parse_headers(head);
    let ct_raw = header(&headers, "content-type").unwrap_or("text/plain");
    let (ctype, params) = parse_header_params(ct_raw);
    let disp_raw = header(&headers, "content-disposition").unwrap_or("");
    let (disp, disp_params) = parse_header_params(disp_raw);
    let cte = Encoding::parse(header(&headers, "content-transfer-encoding").unwrap_or(""));
    let filename = param(&disp_params, "filename")
        .or_else(|| param(&params, "name"))
        .map(|s| decode_encoded_words(&s));
    let is_attachment = disp.eq_ignore_ascii_case("attachment") || filename.is_some();

    if ctype.starts_with("multipart/")
        && let Some(boundary) = param(&params, "boundary")
        && !boundary.is_empty()
    {
        for (start, part) in split_multipart(body, &boundary) {
            parse_entity(part, base + body_off + start, depth + 1, out, parts);
        }
        return;
    }

    let decoded_text = |charset: &str| -> String {
        let bytes = decode_transfer(body, cte);
        let cs = param(&params, "charset").unwrap_or_else(|| charset.to_string());
        decode_charset(&bytes, &cs)
    };

    if ctype.eq_ignore_ascii_case("text/plain") && !is_attachment {
        let text = decoded_text("utf-8");
        if out.text.as_ref().is_none_or(|t| t.trim().is_empty()) && !text.trim().is_empty() {
            out.text = Some(text);
        }
        return;
    }
    if ctype.eq_ignore_ascii_case("text/html") && !is_attachment {
        let html = decoded_text("utf-8");
        if out.html.is_none() && !html.trim().is_empty() {
            out.html = Some(html);
        }
        return;
    }

    let name = filename.unwrap_or_else(|| {
        let ext = ext_for_mime(&ctype);
        if ext.is_empty() {
            "attachment.bin".into()
        } else {
            format!("attachment{ext}")
        }
    });
    let cid = header(&headers, "content-id")
        .map(|s| s.trim().trim_matches(['<', '>']).to_string())
        .filter(|s| !s.is_empty());
    let inline = disp.eq_ignore_ascii_case("inline") && !is_attachment;
    out.attachments.push(Attachment {
        name: sanitize_name(&name),
        mime: ctype,
        size: decoded_size(body, cte),
        start: base + body_off,
        len: body.len(),
        encoding: cte,
        inline,
        cid,
    });
}

fn split_multipart<'a>(body: &'a [u8], boundary: &str) -> Vec<(usize, &'a [u8])> {
    let marker = format!("--{boundary}");
    let mb = marker.as_bytes();
    let mut parts = Vec::new();
    let mut part_start: Option<usize> = None;
    let mut i = 0usize;
    while i <= body.len() {
        let line_end = body[i..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|n| i + n)
            .unwrap_or(body.len());
        let next = if line_end < body.len() {
            line_end + 1
        } else {
            body.len()
        };
        let mut line = &body[i..line_end];
        if line.ends_with(b"\r") {
            line = &line[..line.len() - 1];
        }
        if line.starts_with(mb) {
            let rest = &line[mb.len()..];
            let closing = rest.starts_with(b"--");
            if let Some(start) = part_start.take() {
                let mut end = i;
                if end > start && end >= 2 && &body[end - 2..end] == b"\r\n" {
                    end -= 2;
                } else if end > start && body[end - 1] == b'\n' {
                    end -= 1;
                }
                if end >= start {
                    parts.push((start, &body[start..end]));
                }
            }
            if !closing {
                part_start = Some(next);
            }
        }
        if line_end >= body.len() {
            break;
        }
        i = next;
    }
    if let Some(start) = part_start
        && start <= body.len()
    {
        let mut end = body.len();
        if end > start && end >= 2 && &body[end - 2..end] == b"\r\n" {
            end -= 2;
        } else if end > start && body[end - 1] == b'\n' {
            end -= 1;
        }
        if end >= start {
            parts.push((start, &body[start..end]));
        }
    }
    parts
}

fn parse_header_params(s: &str) -> (String, Vec<(String, String)>) {
    let mut chunks = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in s.chars() {
        if escaped {
            cur.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && quoted {
            escaped = true;
            continue;
        }
        if c == '"' {
            quoted = !quoted;
            continue;
        }
        if c == ';' && !quoted {
            chunks.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    chunks.push(cur);
    let main = chunks
        .first()
        .map(|x| x.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let mut params = Vec::new();
    for chunk in chunks.iter().skip(1) {
        if let Some((k, v)) = chunk.split_once('=') {
            let mut key = k.trim().to_ascii_lowercase();
            let mut val = v.trim().trim_matches('"').to_string();
            if let Some(base) = key.strip_suffix('*') {
                key = base.to_string();
                if let Some((cs, rest)) = val.split_once("''").or_else(|| val.split_once('\'')) {
                    let _ = cs;
                    val = rest.to_string();
                }
                val = percent_decode_text(&val);
            }
            params.push((key, val));
        }
    }
    (main, params)
}

fn param(params: &[(String, String)], key: &str) -> Option<String> {
    params
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.clone())
}

fn percent_decode_text(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn ext_for_mime(ct: &str) -> &'static str {
    match ct {
        "image/jpeg" | "image/jpg" => ".jpg",
        "image/png" => ".png",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "application/pdf" => ".pdf",
        "text/calendar" => ".ics",
        "text/csv" => ".csv",
        "video/mp4" => ".mp4",
        "audio/mpeg" => ".mp3",
        _ => "",
    }
}

pub fn sanitize_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let bad =
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
        out.push(if bad { '_' } else { c });
    }
    let out = out.trim().trim_matches('.').to_string();
    if out.is_empty() || out == "." || out == ".." {
        "attachment.bin".into()
    } else {
        out.chars().take(120).collect()
    }
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decoded_size(body: &[u8], enc: Encoding) -> usize {
    match enc {
        Encoding::Base64 => {
            let n = body.iter().filter(|&&b| !b.is_ascii_whitespace()).count();
            let pad = body
                .iter()
                .rev()
                .filter(|&&b| !b.is_ascii_whitespace())
                .take(2)
                .filter(|&&b| b == b'=')
                .count();
            (n / 4 * 3).saturating_sub(pad)
        }
        Encoding::QuotedPrintable => {
            let mut i = 0usize;
            let mut n = 0usize;
            while i < body.len() {
                if body[i] == b'=' {
                    if i + 2 < body.len() && body[i + 1] == b'\r' && body[i + 2] == b'\n' {
                        i += 3;
                        continue;
                    }
                    if i + 1 < body.len() && body[i + 1] == b'\n' {
                        i += 2;
                        continue;
                    }
                    if i + 2 < body.len()
                        && hex(body[i + 1]).is_some()
                        && hex(body[i + 2]).is_some()
                    {
                        n += 1;
                        i += 3;
                        continue;
                    }
                }
                n += 1;
                i += 1;
            }
            n
        }
        _ => body.len(),
    }
}

fn decode_transfer(body: &[u8], enc: Encoding) -> Vec<u8> {
    match enc {
        Encoding::Base64 => decode_base64(body),
        Encoding::QuotedPrintable => decode_quoted_printable(body),
        _ => body.to_vec(),
    }
}

pub fn decode_base64(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for &b in input {
        let v = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ if b.is_ascii_whitespace() => continue,
            _ => continue,
        };
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

pub fn encode_base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn decode_quoted_printable(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        if input[i] == b'=' {
            if i + 2 < input.len() && input[i + 1] == b'\r' && input[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 1 < input.len() && input[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if i + 2 < input.len()
                && let (Some(h), Some(l)) = (hex(input[i + 1]), hex(input[i + 2]))
            {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

pub fn decode_charset(bytes: &[u8], charset: &str) -> String {
    let cs = charset.trim().to_ascii_lowercase();
    if cs.contains("1251") || cs == "cp-1251" {
        let mut out = String::with_capacity(bytes.len());
        for &b in bytes {
            let c = match b {
                0xA8 => 'Ё',
                0xB8 => 'ё',
                0xC0..=0xFF => char::from_u32(0x0410 + (b as u32 - 0xC0)).unwrap_or('?'),
                _ => char::from_u32(b as u32).unwrap_or('?'),
            };
            out.push(c);
        }
        return out;
    }
    if cs.contains("8859-1") || cs.contains("latin1") || cs.contains("1252") {
        return bytes.iter().map(|&b| b as char).collect();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Decodes RFC 2047 encoded words such as `=?UTF-8?B?...?=`.
pub fn decode_encoded_words(s: &str) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        if bytes[i..].starts_with(b"=?")
            && let Some((text, end)) = decode_word(s, i)
        {
            out.push_str(&text);
            i = end;
            // Whitespace between adjacent encoded words is dropped.
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j..].starts_with(b"=?") {
                i = j;
            }
            continue;
        }
        let c = s[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

fn decode_word(s: &str, start: usize) -> Option<(String, usize)> {
    let rest = &s[start + 2..];
    let q1 = rest.find('?')?;
    let charset = &rest[..q1];
    let after = &rest[q1 + 1..];
    let q2 = after.find('?')?;
    let enc = &after[..q2];
    let after = &after[q2 + 1..];
    let end = after.find("?=")?;
    let data = &after[..end];
    let raw = match enc.to_ascii_lowercase().as_str() {
        "b" => decode_base64(data.as_bytes()),
        "q" => {
            let bytes = data.as_bytes();
            let mut v = Vec::new();
            let mut i = 0usize;
            while i < bytes.len() {
                if bytes[i] == b'_' {
                    v.push(b' ');
                    i += 1;
                } else if bytes[i] == b'=' && i + 2 < bytes.len() {
                    if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                        v.push(h * 16 + l);
                        i += 3;
                        continue;
                    }
                    v.push(bytes[i]);
                    i += 1;
                } else {
                    v.push(bytes[i]);
                    i += 1;
                }
            }
            v
        }
        _ => return None,
    };
    let text = decode_charset(&raw, charset);
    Some((text, start + 2 + q1 + 1 + q2 + 1 + end + 2))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub name: String,
    pub email: String,
}

impl Address {
    pub fn display(&self) -> String {
        if self.name.trim().is_empty() {
            self.email.clone()
        } else {
            format!("{} <{}>", self.name.trim(), self.email)
        }
    }
}

/// Splits an address header into addresses, accepting `Name <a@b>`.
pub fn parse_addresses(s: &str) -> Vec<Address> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut in_angle = false;
    let mut escaped = false;
    for c in s.chars() {
        if escaped {
            cur.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && in_quote {
            escaped = true;
            cur.push(c);
            continue;
        }
        if c == '"' && !in_angle {
            in_quote = !in_quote;
            cur.push(c);
            continue;
        }
        if c == '<' && !in_quote {
            in_angle = true;
            cur.push(c);
            continue;
        }
        if c == '>' && !in_quote {
            in_angle = false;
            cur.push(c);
            continue;
        }
        if (c == ',' || c == ';') && !in_quote && !in_angle {
            items.push(std::mem::take(&mut cur));
            continue;
        }
        cur.push(c);
    }
    items.push(cur);
    let mut out = Vec::new();
    for item in items {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        if let (Some(a), Some(b)) = (item.rfind('<'), item.rfind('>'))
            && b > a
        {
            let email = item[a + 1..b].trim().to_string();
            let name = item[..a].trim().trim_matches('"').to_string();
            if !email.is_empty() {
                out.push(Address {
                    name: decode_encoded_words(&name),
                    email,
                });
            }
            continue;
        }
        let email = item.trim_matches('"').trim().to_string();
        if email.contains('@') {
            out.push(Address {
                name: String::new(),
                email: decode_encoded_words(&email),
            });
        }
    }
    out
}

pub fn address_emails(s: &str) -> Vec<String> {
    parse_addresses(s).into_iter().map(|a| a.email).collect()
}

fn format_address_header(raw: &str) -> String {
    let addrs = parse_addresses(raw);
    if addrs.is_empty() {
        return decode_encoded_words(raw.trim());
    }
    addrs
        .iter()
        .map(Address::display)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The first address's display form, for the message reader and list.
pub fn first_address(s: &str) -> Address {
    parse_addresses(s)
        .into_iter()
        .next()
        .unwrap_or_else(|| Address {
            name: String::new(),
            email: s.trim().to_string(),
        })
}

/// Parses an RFC 2822 Date header into seconds since the Unix epoch.
pub fn parse_date(s: &str) -> i64 {
    let s = s.trim();
    if s.is_empty() {
        return 0;
    }
    let cleaned: String = {
        let mut out = String::new();
        let mut depth = 0usize;
        for c in s.chars() {
            if c == '(' {
                depth += 1;
                continue;
            }
            if c == ')' && depth > 0 {
                depth -= 1;
                continue;
            }
            if depth == 0 {
                out.push(c);
            }
        }
        out
    };
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let mut i = 0usize;
    let first = words.first().copied().unwrap_or("");
    if first.ends_with(',')
        || (first.len() <= 4
            && first.chars().all(|c| c.is_ascii_alphabetic())
            && words
                .get(1)
                .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit())))
    {
        i = 1;
    }
    let day: u32 = words.get(i).and_then(|w| w.parse().ok()).unwrap_or(1);
    let month = words
        .get(i + 1)
        .and_then(|m| {
            let m = m.trim_end_matches(',').to_ascii_lowercase();
            let names = [
                "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
            ];
            names.iter().position(|n| *n == m).map(|n| n as u32 + 1)
        })
        .unwrap_or(1);
    let year_raw: i32 = words
        .get(i + 2)
        .and_then(|w| w.parse().ok())
        .unwrap_or(1970);
    let year = if year_raw < 100 {
        if year_raw < 70 {
            year_raw + 2000
        } else {
            year_raw + 1900
        }
    } else {
        year_raw
    };
    let mut hour = 0u32;
    let mut minute = 0u32;
    let mut second = 0u32;
    if let Some(t) = words.get(i + 3) {
        let parts: Vec<&str> = t.split(':').collect();
        hour = parts.first().and_then(|v| v.parse().ok()).unwrap_or(0);
        minute = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
        second = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
    }
    let mut offset = 0i64;
    if let Some(tz) = words.get(i + 4) {
        let tz = tz.trim();
        if (tz.starts_with('+') || tz.starts_with('-')) && tz.len() >= 5 {
            let sign = if tz.starts_with('-') { -1 } else { 1 };
            let dig: String = tz.chars().filter(|c| c.is_ascii_digit()).collect();
            if dig.len() >= 4 {
                let h: i64 = dig[..2].parse().unwrap_or(0);
                let m: i64 = dig[2..4].parse().unwrap_or(0);
                offset = sign * (h * 3600 + m * 60);
            }
        }
    }
    let days = days_from_civil(year as i64, month as i64, day as i64);
    days * 86_400 + hour as i64 * 3600 + minute as i64 * 60 + second as i64 - offset
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}

/// A short list date: time for today, day and month this year, full date
/// before that.
pub fn short_date(epoch: i64, now: i64) -> String {
    if epoch <= 0 {
        return String::new();
    }
    let l = gh0st_app::rt::local_at(epoch);
    let n = gh0st_app::rt::local_at(now);
    if l.year == n.year && l.yday == n.yday {
        format!("{:02}:{:02}", l.hour, l.minute)
    } else if l.year == n.year {
        format!("{} {}", l.day, gh0st_core::rt::month_short(l.month))
    } else {
        format!(
            "{} {} {}",
            l.day,
            gh0st_core::rt::month_short(l.month),
            l.year
        )
    }
}

pub fn format_date(epoch: i64) -> String {
    const DOW: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MON: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = epoch.div_euclid(86_400);
    let secs = epoch.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let dow = DOW[(days.rem_euclid(7)) as usize];
    let h = secs / 3600;
    let mi = (secs % 3600) / 60;
    let se = secs % 60;
    format!(
        "{dow}, {:02} {} {y} {:02}:{:02}:{:02} +0000",
        d,
        MON[(m as usize).saturating_sub(1).min(11)],
        h,
        mi,
        se
    )
}

static SEQ: AtomicU64 = AtomicU64::new(1);

pub struct OutgoingAttachment {
    pub name: String,
    pub bytes: Vec<u8>,
}

pub struct Draft {
    pub from: String,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    pub in_reply_to: String,
    pub references: String,
    pub attachments: Vec<OutgoingAttachment>,
}

fn check_header(s: &str) -> Result<(), String> {
    if s.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
        return Err("A header can't hold a line break.".into());
    }
    Ok(())
}

fn encode_name(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii() && !c.is_ascii_control()) && !s.contains("=?") {
        s.to_string()
    } else {
        format!("=?UTF-8?B?{}?=", encode_base64(s.as_bytes()))
    }
}

fn address_header(s: &str) -> String {
    parse_addresses(s)
        .iter()
        .map(|a| {
            if a.name.is_empty() {
                a.email.clone()
            } else {
                format!("{} <{}>", encode_name(&a.name), a.email)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn base64_lines(bytes: &[u8]) -> String {
    let encoded = encode_base64(bytes);
    let mut out = String::new();
    for chunk in encoded.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        out.push_str("\r\n");
    }
    out
}

/// Builds the raw RFC 5322 message for SMTP. Recipients and headers come in
/// `draft`; both plain text and every attachment are base64-encoded UTF-8.
pub fn build_message(draft: &Draft, now: i64) -> Result<Vec<u8>, String> {
    check_header(&draft.from)?;
    check_header(&draft.to)?;
    check_header(&draft.cc)?;
    check_header(&draft.bcc)?;
    check_header(&draft.subject)?;
    check_header(&draft.in_reply_to)?;
    check_header(&draft.references)?;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let domain = draft
        .from
        .rsplit_once('@')
        .map(|(_, d)| d)
        .unwrap_or("localhost");
    let boundary = format!("cpz-mail-{}-{}-{}", now, std::process::id(), seq);
    let mut out = String::new();
    let to = address_header(&draft.to);
    let cc = address_header(&draft.cc);
    let subject = encode_name(&draft.subject);
    out.push_str(&format!("From: {}\r\n", draft.from.trim()));
    if !to.is_empty() {
        out.push_str(&format!("To: {to}\r\n"));
    }
    if !cc.is_empty() {
        out.push_str(&format!("Cc: {cc}\r\n"));
    }
    out.push_str(&format!("Subject: {subject}\r\n"));
    out.push_str(&format!("Date: {}\r\n", format_date(now)));
    out.push_str(&format!("Message-ID: <cpz-mail-{now}-{seq}@{domain}>\r\n"));
    if !draft.in_reply_to.trim().is_empty() {
        out.push_str(&format!("In-Reply-To: {}\r\n", draft.in_reply_to.trim()));
    }
    if !draft.references.trim().is_empty() {
        out.push_str(&format!("References: {}\r\n", draft.references.trim()));
    }
    out.push_str("MIME-Version: 1.0\r\n");
    if draft.attachments.is_empty() {
        out.push_str("Content-Type: text/plain; charset=utf-8\r\n");
        out.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
        out.push_str(&base64_lines(draft.body.as_bytes()));
    } else {
        out.push_str(&format!(
            "Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"
        ));
        out.push_str(&format!("--{boundary}\r\n"));
        out.push_str("Content-Type: text/plain; charset=utf-8\r\n");
        out.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
        out.push_str(&base64_lines(draft.body.as_bytes()));
        for a in &draft.attachments {
            let name = sanitize_name(&a.name);
            let encoded_name = encode_name(&name);
            out.push_str(&format!("\r\n--{boundary}\r\n"));
            out.push_str(&format!(
                "Content-Type: application/octet-stream; name=\"{encoded_name}\"\r\n"
            ));
            out.push_str("Content-Transfer-Encoding: base64\r\n");
            out.push_str(&format!(
                "Content-Disposition: attachment; filename=\"{encoded_name}\"\r\n\r\n"
            ));
            out.push_str(&base64_lines(&a.bytes));
        }
        out.push_str(&format!("\r\n--{boundary}--\r\n"));
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MULTI: &str = concat!(
        "From: =?UTF-8?B?QWxpY2Ug0J7Qu9C10L3QsA==?= <alice@example.com>\r\n",
        "To: Bob <bob@example.com>\r\n",
        "Subject: =?UTF-8?Q?Hello_=D0=BC=D0=B8=D1=80?=\r\n",
        "Date: Mon, 01 Jan 2024 10:00:00 +0000\r\n",
        "Message-ID: <abc@example.com>\r\n",
        "Content-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n",
        "--b1\r\n",
        "Content-Type: multipart/alternative; boundary=\"b2\"\r\n\r\n",
        "--b2\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "Content-Transfer-Encoding: quoted-printable\r\n\r\n",
        "Plain text=21\r\n",
        "--b2\r\n",
        "Content-Type: text/html; charset=utf-8\r\n\r\n",
        "<html><body><p>HTML text</p></body></html>\r\n",
        "--b2--\r\n",
        "--b1\r\n",
        "Content-Type: application/pdf; name=\"report.pdf\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "Content-Disposition: attachment; filename=\"report.pdf\"\r\n\r\n",
        "JVBERi0xLjQK\r\n",
        "--b1--\r\n",
    );

    #[test]
    fn multipart_keeps_text_html_and_attachment_offsets() {
        let raw = MULTI.as_bytes();
        let p = parse(raw);
        assert_eq!(p.from, "Alice Олена <alice@example.com>");
        assert_eq!(p.subject, "Hello мир");
        assert_eq!(p.text.as_deref(), Some("Plain text!"));
        assert_eq!(
            p.html.as_deref().map(str::trim),
            Some("<html><body><p>HTML text</p></body></html>")
        );
        assert_eq!(p.attachments.len(), 1);
        let a = &p.attachments[0];
        assert_eq!(a.name, "report.pdf");
        assert_eq!(extract_attachment(raw, a), b"%PDF-1.4\n");
        assert_eq!(parse_date("Mon, 01 Jan 2024 10:00:00 +0000"), 1_704_103_200);
    }

    #[test]
    fn base64_round_trips_and_quoted_printable_decodes() {
        assert_eq!(decode_base64(b"aGVsbG8="), b"hello");
        assert_eq!(decode_base64(b"aGVs bG8"), b"hello");
        assert_eq!(decode_quoted_printable(b"a=3Db=\r\nc"), b"a=bc");
        assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
    }

    #[test]
    fn addresses_and_encoded_words_read_well() {
        let a = parse_addresses("Alice <a@b.c>, \"Bob, B\" <b@c.d>");
        assert_eq!(a.len(), 2);
        assert_eq!(a[1].name, "Bob, B");
        assert_eq!(
            first_address("=?UTF-8?B?0J7Qu9C10L3QsA==?= <a@b.c>").email,
            "a@b.c"
        );
        assert!(parse_addresses("nobody").is_empty());
    }

    #[test]
    fn compose_builds_a_multipart_message_that_parses_back() {
        let draft = Draft {
            from: "alice@example.com".into(),
            to: "Bob <bob@example.com>".into(),
            cc: String::new(),
            bcc: String::new(),
            subject: "Привіт".into(),
            body: "Hello\nfrom tests".into(),
            in_reply_to: "<x@y>".into(),
            references: "<x@y>".into(),
            attachments: vec![OutgoingAttachment {
                name: "note.txt".into(),
                bytes: b"attached".to_vec(),
            }],
        };
        let raw = build_message(&draft, 1_704_103_200).unwrap();
        let p = parse(&raw);
        assert_eq!(p.subject, "Привіт");
        assert_eq!(p.to, "Bob <bob@example.com>");
        assert_eq!(p.text.as_deref().map(str::trim), Some("Hello\nfrom tests"));
        assert_eq!(p.attachments.len(), 1);
        assert_eq!(p.attachments[0].name, "note.txt");
        assert_eq!(extract_attachment(&raw, &p.attachments[0]), b"attached");
        assert!(p.attachments[0].mime == "application/octet-stream");
    }

    #[test]
    fn dates_format_back_and_forth() {
        assert_eq!(parse_date("1 Jan 2024 10:00:00 -0700"), 1_704_128_400);
        let s = format_date(1_704_103_200);
        assert!(s.contains("01 Jan 2024 10:00:00 +0000"), "{s}");
    }
}
