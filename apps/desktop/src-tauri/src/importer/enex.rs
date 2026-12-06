use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::PathBuf;

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine;
use chrono::{DateTime, NaiveDate, Utc};
use tauri::{AppHandle, Emitter, Manager};

use crate::attachments::{canonical_media_url, guess_mime_type, write_blob_if_missing};
use crate::commands::AppState;
use crate::crypto::sha256_hex;
use crate::error::AppError;
use crate::models::{
    CreateNoteInput, CreateNotebookInput, EnexImportReport, ImportProgressEvent,
};

use super::{escape_html_text, unquote_import_path};

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
    0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
    0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
    0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
    0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
    0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
    0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
    0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
    0xeb86d391,
];

/// Pure Rust RFC 1321 MD5 returning lowercase 32-char hex (used for Evernote `<en-media hash>` matching).
pub fn md5_hex(input: &[u8]) -> String {
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = input.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    for chunk in padded.chunks_exact(64) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }

        let mut a = a0;
        let mut b = b0;
        let mut c = c0;
        let mut d = d0;

        for i in 0..64 {
            let (f, g) = if i < 16 {
                ((b & c) | ((!b) & d), i)
            } else if i < 32 {
                ((d & b) | ((!d) & c), (5 * i + 1) % 16)
            } else if i < 48 {
                (b ^ c ^ d, (3 * i + 5) % 16)
            } else {
                (c ^ (b | (!d)), (7 * i) % 16)
            };

            let sum = a.wrapping_add(f).wrapping_add(MD5_K[i]).wrapping_add(m[g]);
            let rot = sum.rotate_left(MD5_S[i]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(rot);
        }

        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = String::with_capacity(32);
    for word in [a0, b0, c0, d0] {
        for byte in word.to_le_bytes() {
            out.push_str(&format!("{byte:02x}"));
        }
    }
    out
}

/// Parses Evernote compact UTC timestamps (`YYYYMMDDTHHMMSSZ`) or RFC 3339 strings into ISO UTC strings.
pub fn parse_enex_timestamp(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let bytes = trimmed.as_bytes();
    if trimmed.is_ascii()
        && bytes.len() == 16
        && (bytes[8] == b'T' || bytes[8] == b't')
        && (bytes[15] == b'Z' || bytes[15] == b'z')
    {
        if let (Ok(y), Ok(m), Ok(d), Ok(hh), Ok(mm), Ok(ss)) = (
            trimmed[0..4].parse::<i32>(),
            trimmed[4..6].parse::<u32>(),
            trimmed[6..8].parse::<u32>(),
            trimmed[9..11].parse::<u32>(),
            trimmed[11..13].parse::<u32>(),
            trimmed[13..15].parse::<u32>(),
        ) {
            if let Some(date) = NaiveDate::from_ymd_opt(y, m, d) {
                if let Some(naive_dt) = date.and_hms_opt(hh, mm, ss) {
                    return Some(DateTime::<Utc>::from_naive_utc_and_offset(naive_dt, Utc).to_rfc3339());
                }
            }
            return None;
        }
    }

    DateTime::parse_from_rfc3339(trimmed)
        .ok()
        .map(|dt| dt.with_timezone(&Utc).to_rfc3339())
}

fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some(rel) = input[cursor..].find('&') {
        let start = cursor + rel;
        out.push_str(&input[cursor..start]);
        if let Some(semi_rel) = input[start..].find(';') {
            let semi = start + semi_rel;
            let entity = &input[start + 1..semi];
            if entity.len() <= 16 {
                let decoded = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                        u32::from_str_radix(&entity[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    _ if entity.starts_with('#') => entity[1..]
                        .parse::<u32>()
                        .ok()
                        .and_then(char::from_u32),
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    cursor = semi + 1;
                    continue;
                }
            }
        }
        out.push('&');
        cursor = start + 1;
    }
    out.push_str(&input[cursor..]);
    out
}

fn ends_with_close_note(buf: &[u8]) -> bool {
    let Some(without_gt) = buf.strip_suffix(b">") else {
        return false;
    };
    let trimmed_len = without_gt
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map(|i| i + 1)
        .unwrap_or(0);
    let trimmed = &without_gt[..trimmed_len];
    trimmed.len() >= 6 && trimmed[trimmed.len() - 6..].eq_ignore_ascii_case(b"</note")
}

struct EnexNoteStream<R: Read> {
    reader: R,
    buf: Vec<u8>,
    pos: usize,
    len: usize,
    eof: bool,
    bytes_read: u64,
    saw_en_export: bool,
    export_match_idx: usize,
    in_note: bool,
    in_cdata: bool,
    open_match_idx: usize,
    note_buf: Vec<u8>,
}

impl<R: Read> EnexNoteStream<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            buf: vec![0u8; 65_536],
            pos: 0,
            len: 0,
            eof: false,
            bytes_read: 0,
            saw_en_export: false,
            export_match_idx: 0,
            in_note: false,
            in_cdata: false,
            open_match_idx: 0,
            note_buf: Vec::new(),
        }
    }

    fn next_note(&mut self) -> Result<Option<Vec<u8>>, AppError> {
        const OPEN_PREFIX: &[u8; 5] = b"<note";
        const EXPORT_PREFIX: &[u8; 10] = b"<en-export";

        loop {
            if self.pos >= self.len {
                if self.eof {
                    return Ok(None);
                }
                let n = self
                    .reader
                    .read(&mut self.buf)
                    .map_err(|e| AppError::InvalidInput(format!("讀取 .enex 檔案失敗：{e}")))?;
                if n == 0 {
                    self.eof = true;
                    return Ok(None);
                }
                self.pos = 0;
                self.len = n;
                self.bytes_read += n as u64;
            }

            while self.pos < self.len {
                let b = self.buf[self.pos];
                self.pos += 1;

                if !self.saw_en_export {
                    let target = EXPORT_PREFIX[self.export_match_idx];
                    if b.to_ascii_lowercase() == target {
                        self.export_match_idx += 1;
                        if self.export_match_idx == EXPORT_PREFIX.len() {
                            self.saw_en_export = true;
                            self.export_match_idx = 0;
                        }
                    } else if b == b'<' {
                        self.export_match_idx = 1;
                    } else {
                        self.export_match_idx = 0;
                    }
                }

                if !self.in_note {
                    if self.open_match_idx == OPEN_PREFIX.len() {
                        if b == b'>' || b.is_ascii_whitespace() {
                            self.in_note = true;
                            self.in_cdata = false;
                            self.open_match_idx = 0;
                            self.note_buf.clear();
                            self.note_buf.extend_from_slice(OPEN_PREFIX);
                            self.note_buf.push(b);
                            continue;
                        } else if b == b'<' {
                            self.open_match_idx = 1;
                        } else {
                            self.open_match_idx = 0;
                        }
                    } else {
                        let target = OPEN_PREFIX[self.open_match_idx];
                        if b.to_ascii_lowercase() == target {
                            self.open_match_idx += 1;
                        } else if b == b'<' {
                            self.open_match_idx = 1;
                        } else {
                            self.open_match_idx = 0;
                        }
                    }
                } else {
                    self.note_buf.push(b);
                    if self.in_cdata {
                        if self.note_buf.ends_with(b"]]>") {
                            self.in_cdata = false;
                        }
                    } else if self.note_buf.len() >= 9
                        && self.note_buf[self.note_buf.len() - 9..].eq_ignore_ascii_case(b"<![cdata[")
                    {
                        self.in_cdata = true;
                    } else if b == b'>' && ends_with_close_note(&self.note_buf) {
                        self.in_note = false;
                        self.in_cdata = false;
                        return Ok(Some(std::mem::take(&mut self.note_buf)));
                    }
                }
            }
        }
    }
}

#[derive(Debug, Default)]
struct ParsedEnexResource {
    md5: String,
    filename: String,
    mime_type: String,
    bytes: Vec<u8>,
}

#[derive(Debug, Default)]
struct ParsedEnexNote {
    title: String,
    raw_content: String,
    source_url: Option<String>,
    tags: Vec<String>,
    created_at: Option<String>,
    updated_at: Option<String>,
    resources: Vec<ParsedEnexResource>,
}

fn unwrap_content_payload(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Extract concatenated CDATA sections if present; otherwise decode XML entities.
    if trimmed.contains("<![CDATA[") {
        let mut out = String::with_capacity(trimmed.len());
        let mut cursor = 0usize;
        while let Some(rel) = trimmed[cursor..].find("<![CDATA[") {
            let start = cursor + rel;
            let between = &trimmed[cursor..start];
            if !between.trim().is_empty() {
                out.push_str(&decode_xml_entities(between));
            }
            let body_start = start + "<![CDATA[".len();
            if let Some(end_rel) = trimmed[body_start..].find("]]>") {
                let body_end = body_start + end_rel;
                out.push_str(&trimmed[body_start..body_end]);
                cursor = body_end + "]]>".len();
            } else {
                out.push_str(&trimmed[body_start..]);
                cursor = trimmed.len();
                break;
            }
        }
        if cursor < trimmed.len() {
            let tail = &trimmed[cursor..];
            if !tail.trim().is_empty() {
                out.push_str(&decode_xml_entities(tail));
            }
        }
        out
    } else {
        decode_xml_entities(trimmed)
    }
}

fn decode_enex_base64(raw: &str) -> Option<Vec<u8>> {
    let clean: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if clean.is_empty() {
        return None;
    }
    STANDARD
        .decode(clean.as_bytes())
        .or_else(|_| STANDARD_NO_PAD.decode(clean.as_bytes()))
        .ok()
}

fn parse_single_note_xml(raw_xml: &str) -> ParsedEnexNote {
    let mut note = ParsedEnexNote::default();
    let mut stack: Vec<(String, usize)> = Vec::new();

    let mut cur_res_data: Option<String> = None;
    let mut cur_res_mime: Option<String> = None;
    let mut cur_res_filename: Option<String> = None;

    let bytes = raw_xml.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }

        if raw_xml[i..].starts_with("<![CDATA[") {
            if let Some(end_rel) = raw_xml[i + 9..].find("]]>") {
                i = i + 9 + end_rel + 3;
            } else {
                break;
            }
            continue;
        }

        if raw_xml[i..].starts_with("<!--") {
            if let Some(end_rel) = raw_xml[i + 4..].find("-->") {
                i = i + 4 + end_rel + 3;
            } else {
                break;
            }
            continue;
        }

        // Find matching '>' outside quotes
        let mut j = i + 1;
        let mut quote: Option<u8> = None;
        while j < bytes.len() {
            let b = bytes[j];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'>' {
                break;
            }
            j += 1;
        }
        if j >= bytes.len() {
            break;
        }

        let tag_raw = raw_xml[i + 1..j].trim();
        let next_pos = j + 1;

        if tag_raw.is_empty() || tag_raw.starts_with('?') || tag_raw.starts_with('!') {
            i = next_pos;
            continue;
        }

        if let Some(close_name_raw) = tag_raw.strip_prefix('/') {
            let close_name = close_name_raw
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();

            if let Some(pos_in_stack) = stack.iter().rposition(|(name, _)| *name == close_name) {
                let inner = &raw_xml[stack[pos_in_stack].1..i];
                let path: Vec<&str> = stack.iter().map(|(n, _)| n.as_str()).collect();

                match path.as_slice() {
                    ["note", "title"] => {
                        let t = decode_xml_entities(&unwrap_content_payload(inner)).trim().to_string();
                        if !t.is_empty() {
                            note.title = t;
                        }
                    }
                    ["note", "created"] => {
                        note.created_at = parse_enex_timestamp(inner);
                    }
                    ["note", "updated"] => {
                        note.updated_at = parse_enex_timestamp(inner);
                    }
                    ["note", "tag"] => {
                        let tag = decode_xml_entities(&unwrap_content_payload(inner))
                            .trim()
                            .to_string();
                        if !tag.is_empty() {
                            note.tags.push(tag);
                        }
                    }
                    ["note", "note-attributes", "source-url"] => {
                        let u = decode_xml_entities(&unwrap_content_payload(inner))
                            .trim()
                            .to_string();
                        if !u.is_empty() {
                            note.source_url = Some(u);
                        }
                    }
                    ["note", "content"] => {
                        note.raw_content = unwrap_content_payload(inner);
                    }
                    ["note", "resource", "data"] => {
                        cur_res_data = Some(inner.to_string());
                    }
                    ["note", "resource", "mime"] => {
                        let m = decode_xml_entities(inner).trim().to_string();
                        if !m.is_empty() {
                            cur_res_mime = Some(m);
                        }
                    }
                    ["note", "resource", "resource-attributes", "file-name"] => {
                        let f = decode_xml_entities(&unwrap_content_payload(inner))
                            .trim()
                            .to_string();
                        if !f.is_empty() {
                            cur_res_filename = Some(f);
                        }
                    }
                    ["note", "resource"] => {
                        if let Some(raw_b64) = cur_res_data.take() {
                            if let Some(res_bytes) = decode_enex_base64(&raw_b64) {
                                let md5 = md5_hex(&res_bytes);
                                let mime = cur_res_mime
                                    .take()
                                    .unwrap_or_else(|| "application/octet-stream".into());
                                let ext = mime
                                    .split('/')
                                    .nth(1)
                                    .and_then(|s| s.split('+').next())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("bin");
                                let fname = cur_res_filename
                                    .take()
                                    .unwrap_or_else(|| format!("attachment.{ext}"));
                                note.resources.push(ParsedEnexResource {
                                    md5,
                                    filename: fname,
                                    mime_type: mime,
                                    bytes: res_bytes,
                                });
                            }
                        }
                        cur_res_mime = None;
                        cur_res_filename = None;
                    }
                    _ => {}
                }

                stack.truncate(pos_in_stack);
            }
        } else {
            let self_closing = tag_raw.ends_with('/');
            let name = tag_raw
                .trim_end_matches('/')
                .split(|c: char| c.is_ascii_whitespace())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();

            if !self_closing && !name.is_empty() {
                if name == "resource" && stack.len() == 1 && stack[0].0 == "note" {
                    cur_res_data = None;
                    cur_res_mime = None;
                    cur_res_filename = None;
                }
                stack.push((name, next_pos));
            }
        }

        i = next_pos;
    }

    if note.title.is_empty() {
        note.title = "匯入的 Evernote 筆記".into();
    }
    if note.updated_at.is_none() {
        note.updated_at = note.created_at.clone();
    }

    note
}

fn find_tag_close_gt(html: &str, from: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut j = from;
    let mut quote: Option<u8> = None;
    while j < bytes.len() {
        let b = bytes[j];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(j);
        }
        j += 1;
    }
    None
}

fn extract_html_attr(attrs: &str, attr_name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let needle = attr_name.as_bytes();
    let mut cursor = 0usize;

    while let Some(rel) = lower[cursor..].find(attr_name) {
        let start = cursor + rel;
        let before_ok = start == 0
            || bytes[start - 1].is_ascii_whitespace()
            || bytes[start - 1] == b'/'
            || bytes[start - 1] == b'<';
        let after_idx = start + needle.len();
        if before_ok && after_idx < bytes.len() {
            let rest = &attrs[after_idx..];
            let trimmed = rest.trim_start();
            if let Some(after_eq) = trimmed.strip_prefix('=') {
                let val_part = after_eq.trim_start();
                if let Some(q) = val_part.as_bytes().first().copied() {
                    if q == b'"' || q == b'\'' {
                        if let Some(end_q) = val_part[1..].find(q as char) {
                            return Some(decode_xml_entities(&val_part[1..1 + end_q]));
                        }
                    } else {
                        let end = val_part
                            .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                            .unwrap_or(val_part.len());
                        return Some(decode_xml_entities(&val_part[..end]));
                    }
                }
            }
        }
        cursor = after_idx;
    }
    None
}

fn extract_en_note_inner_html(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if let Some(open_start) = lower.find("<en-note") {
        if let Some(open_gt) = find_tag_close_gt(raw, open_start + 8) {
            let body_start = open_gt + 1;
            if let Some(close_rel) = lower[body_start..].rfind("</en-note>") {
                return raw[body_start..body_start + close_rel].to_string();
            }
            return raw[body_start..].to_string();
        }
    }

    // Fallback: strip leading <?xml ...?> or <!DOCTYPE ...> declarations
    let mut s = raw.trim().to_string();
    loop {
        let t = s.trim_start();
        if t.starts_with("<?") {
            if let Some(end) = t.find("?>") {
                s = t[end + 2..].to_string();
                continue;
            }
        } else if t
            .as_bytes()
            .get(..9)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"<!doctype"))
        {
            if let Some(end) = t.find('>') {
                s = t[end + 1..].to_string();
                continue;
            }
        }
        break;
    }
    s
}

fn strip_tag_block(html: &str, tag: &str) -> String {
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let mut out = html.to_string();
    let mut search_from = 0usize;
    loop {
        let lower = out.to_ascii_lowercase();
        if search_from >= lower.len() {
            break;
        }
        let Some(rel_start) = lower[search_from..].find(&open_pat) else {
            break;
        };
        let start = search_from + rel_start;
        let after = start + open_pat.len();
        let next_ok = out.as_bytes().get(after).is_some_and(|b| {
            b.is_ascii_whitespace() || *b == b'>' || *b == b'/'
        });
        if !next_ok {
            search_from = after;
            continue;
        }
        if let Some(rel_end) = lower[start..].find(&close_pat) {
            let end = start + rel_end + close_pat.len();
            out.replace_range(start..end, "");
            search_from = start;
        } else if let Some(gt) = find_tag_close_gt(&out, after) {
            out.replace_range(start..gt + 1, "");
            search_from = start;
        } else {
            break;
        }
    }
    out
}

struct StoredEnexResource {
    md5: String,
    sha256: String,
    filename: String,
    mime_type: String,
    size_bytes: i64,
    local_path: String,
    media_url: String,
}

fn rewrite_en_note_tags(
    input: &str,
    stored_resources: &[StoredEnexResource],
    res_by_md5: &HashMap<String, &StoredEnexResource>,
    skipped_res_errors: &HashMap<String, (String, String)>,
) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    let mut rendered_md5: HashSet<String> = HashSet::new();

    while cursor < input.len() {
        let Some(rel_lt) = input[cursor..].find('<') else {
            out.push_str(&input[cursor..]);
            break;
        };
        let start = cursor + rel_lt;
        out.push_str(&input[cursor..start]);

        let rest_bytes = input[start..].as_bytes();
        let is_media = rest_bytes
            .get(..9)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"<en-media"))
            && rest_bytes
                .get(9)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/');
        let is_todo = !is_media
            && rest_bytes
                .get(..8)
                .is_some_and(|b| b.eq_ignore_ascii_case(b"<en-todo"))
            && rest_bytes
                .get(8)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/');

        if is_media {
            if let Some(gt) = find_tag_close_gt(input, start + 9) {
                let attrs = &input[start + 9..gt];
                let self_closing = attrs.trim_end().ends_with('/');
                let mut next = gt + 1;
                if !self_closing {
                    let lower_tail = input[next..].to_ascii_lowercase();
                    if let Some(close_rel) = lower_tail.find("</en-media>") {
                        next += close_rel + "</en-media>".len();
                    }
                }

                let hash = extract_html_attr(attrs, "hash")
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let type_attr = extract_html_attr(attrs, "type")
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let matched = res_by_md5.get(&hash).copied();
                let skipped = skipped_res_errors.get(&hash);
                let is_image = type_attr.starts_with("image/")
                    || matched
                        .map(|r| r.mime_type.to_ascii_lowercase().starts_with("image/"))
                        .unwrap_or(false);

                if let Some((fname, reason)) = skipped {
                    out.push_str(&format!(
                        "<p>📎 附件略過（{}：{}）</p>",
                        escape_html_text(fname),
                        escape_html_text(reason)
                    ));
                } else if is_image {
                    if let Some(res) = matched {
                        rendered_md5.insert(res.md5.clone());
                        out.push_str(&format!(
                            "<img src=\"{}\" alt=\"{}\" />",
                            escape_html_text(&res.media_url),
                            escape_html_text(&res.filename)
                        ));
                    } else if !hash.is_empty() {
                        out.push_str(&format!(
                            "<p>📎 圖片附件（{}）</p>",
                            escape_html_text(&hash)
                        ));
                    }
                } else {
                    let label = matched.map(|r| r.filename.as_str()).unwrap_or("檔案");
                    out.push_str(&format!("<p>📎 附件：{}</p>", escape_html_text(label)));
                }

                cursor = next;
                continue;
            }
        } else if is_todo {
            if let Some(gt) = find_tag_close_gt(input, start + 8) {
                let attrs = &input[start + 8..gt];
                let self_closing = attrs.trim_end().ends_with('/');
                let mut next = gt + 1;
                if !self_closing {
                    let lower_tail = input[next..].to_ascii_lowercase();
                    if let Some(close_rel) = lower_tail.find("</en-todo>") {
                        next += close_rel + "</en-todo>".len();
                    }
                }
                let checked = extract_html_attr(attrs, "checked")
                    .map(|v| v.trim().eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                out.push_str(if checked { "☑ " } else { "☐ " });
                cursor = next;
                continue;
            }
        }

        out.push('<');
        cursor = start + 1;
    }

    for res in stored_resources {
        if !rendered_md5.contains(&res.md5)
            && res.mime_type.to_ascii_lowercase().starts_with("image/")
        {
            out.push_str(&format!(
                "<p><img src=\"{}\" alt=\"{}\" /></p>",
                escape_html_text(&res.media_url),
                escape_html_text(&res.filename)
            ));
        }
    }

    out
}

fn html_to_clean_plain(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    let decoded = decode_xml_entities(&text);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn compute_percent(bytes_read: u64, file_size: u64) -> u8 {
    if file_size == 0 {
        return 100;
    }
    let pct = (bytes_read.saturating_mul(99) / file_size).min(99);
    pct as u8
}

pub fn import_enex_file_with_progress<F>(
    state: &AppState,
    raw_path: &str,
    default_notebook_id: Option<String>,
    use_filename_as_notebook: bool,
    mut on_progress: F,
) -> Result<EnexImportReport, AppError>
where
    F: FnMut(ImportProgressEvent),
{
    let unquoted = unquote_import_path(raw_path);
    if unquoted.is_empty() {
        return Err(AppError::InvalidInput("請輸入有效的 .enex 檔案路徑".into()));
    }

    let path = PathBuf::from(unquoted);
    let is_enex = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("enex"))
        .unwrap_or(false);
    if !is_enex {
        return Err(AppError::InvalidInput("僅支援 .enex 檔案格式".into()));
    }
    if !path.is_file() {
        return Err(AppError::NotFound(format!(
            "找不到檔案：{}",
            path.display()
        )));
    }

    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("notes.enex")
        .to_string();
    let file_size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let file = File::open(&path)?;
    let reader = BufReader::with_capacity(65_536, file);
    let mut stream = EnexNoteStream::new(reader);

    on_progress(ImportProgressEvent {
        filename: filename.clone(),
        notes_imported: 0,
        attachments_imported: 0,
        percent: 0,
        stage: "parsing".into(),
    });

    let mut report = EnexImportReport::default();

    // Resolve target notebook once & load existing tags into fast in-memory lookup
    let (target_notebook_id, mut tag_name_to_local) = {
        let mut db = state
            .db
            .lock()
            .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;

        let nb_id = if use_filename_as_notebook {
            let nb_name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("匯入的筆記本");

            if let Some(found) = db.find_notebook_by_name_and_parent(nb_name, None)? {
                Some(found.id)
            } else {
                let created = db.create_notebook(CreateNotebookInput {
                    name: nb_name.to_string(),
                    ..Default::default()
                })?;
                report.notebooks_imported += 1;
                Some(created.id)
            }
        } else {
            default_notebook_id
        };

        let mut tag_map = HashMap::new();
        for t in db.list_tags()? {
            tag_map.insert(t.name.trim().to_lowercase(), t.id);
        }

        (nb_id, tag_map)
    };

    while let Some(note_bytes) = stream.next_note()? {
        let note_xml = match String::from_utf8(note_bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };
        let parsed = parse_single_note_xml(&note_xml);

        // Skip duplicate notes that were already imported in this notebook
        if let Some(ref created_at) = parsed.created_at {
            let is_dup = {
                let db = state
                    .db
                    .lock()
                    .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;
                db.has_note_with_title_and_created_at(
                    target_notebook_id.as_deref(),
                    &parsed.title,
                    created_at,
                )?
            };
            if is_dup {
                report.skipped_duplicates += 1;
                on_progress(ImportProgressEvent {
                    filename: filename.clone(),
                    notes_imported: report.notes_imported,
                    attachments_imported: report.attachments_imported,
                    percent: compute_percent(stream.bytes_read, file_size),
                    stage: "importing".into(),
                });
                continue;
            }
        }

        // Prepare and write attachment blobs outside DB mutex lock (fault-tolerant per resource)
        let mut stored_resources = Vec::with_capacity(parsed.resources.len());
        let mut skipped_res_errors: HashMap<String, (String, String)> = HashMap::new();
        for res in parsed.resources {
            let sha256 = sha256_hex(&res.bytes).to_lowercase();
            let blob_path = match write_blob_if_missing(&state.attachments_dir, &sha256, &res.bytes)
            {
                Ok(p) => p,
                Err(err) => {
                    skipped_res_errors
                        .insert(res.md5.clone(), (res.filename.clone(), err.to_string()));
                    continue;
                }
            };
            let mime = {
                let trimmed = res.mime_type.trim();
                if trimmed.is_empty() || trimmed == "application/octet-stream" {
                    guess_mime_type(&res.filename, &res.bytes)
                } else {
                    trimmed.to_string()
                }
            };
            let size_bytes = i64::try_from(res.bytes.len()).unwrap_or(i64::MAX);
            let local_path = blob_path.to_string_lossy().to_string();
            let media_url = canonical_media_url(&sha256);

            stored_resources.push(StoredEnexResource {
                md5: res.md5,
                sha256,
                filename: res.filename,
                mime_type: mime,
                size_bytes,
                local_path,
                media_url,
            });
        }

        let mut res_by_md5: HashMap<String, &StoredEnexResource> =
            HashMap::with_capacity(stored_resources.len());
        for res in &stored_resources {
            res_by_md5.insert(res.md5.clone(), res);
        }

        let inner_html = extract_en_note_inner_html(&parsed.raw_content);
        let rewritten_html = rewrite_en_note_tags(
            &inner_html,
            &stored_resources,
            &res_by_md5,
            &skipped_res_errors,
        );
        let mut clean_html = strip_tag_block(&rewritten_html, "script");
        clean_html = strip_tag_block(&clean_html, "style");
        clean_html = strip_tag_block(&clean_html, "iframe");
        clean_html = strip_tag_block(&clean_html, "object");
        let clean_plain = html_to_clean_plain(&clean_html);

        // Lock DB briefly to persist tags, note, and attachment metadata
        {
            let mut db = state
                .db
                .lock()
                .map_err(|_| AppError::Internal("Database mutex poisoned".into()))?;

            let mut tag_ids = Vec::with_capacity(parsed.tags.len());
            let mut seen_tags = HashSet::new();
            for raw_tag in parsed.tags {
                let clean = raw_tag.trim().trim_start_matches('#').trim();
                if clean.is_empty() {
                    continue;
                }
                let lower = clean.to_lowercase();
                let tag_id = if let Some(existing_id) = tag_name_to_local.get(&lower) {
                    existing_id.clone()
                } else {
                    let (tag_row, was_created) = db.get_or_create_tag(clean)?;
                    tag_name_to_local.insert(lower, tag_row.id.clone());
                    if was_created {
                        report.tags_imported += 1;
                    }
                    tag_row.id
                };
                if seen_tags.insert(tag_id.clone()) {
                    tag_ids.push(tag_id);
                }
            }

            let created_note = db.create_note(CreateNoteInput {
                notebook_id: target_notebook_id.clone(),
                title: Some(parsed.title),
                content_html: Some(clean_html),
                content_plain: Some(clean_plain),
                editor_mode: Some("wysiwyg".into()),
                source_url: parsed.source_url,
                is_pinned: Some(false),
                is_trashed: Some(false),
                created_at: parsed.created_at,
                updated_at: parsed.updated_at,
                tag_ids: Some(tag_ids),
            })?;
            report.notes_imported += 1;

            for res in &stored_resources {
                db.insert_or_get_attachment(
                    &created_note.id,
                    &res.sha256,
                    &res.filename,
                    &res.mime_type,
                    res.size_bytes,
                    &res.local_path,
                )?;
                report.attachments_imported += 1;
            }
        }

        on_progress(ImportProgressEvent {
            filename: filename.clone(),
            notes_imported: report.notes_imported,
            attachments_imported: report.attachments_imported,
            percent: compute_percent(stream.bytes_read, file_size),
            stage: "importing".into(),
        });
    }

    if report.notes_imported == 0 && !stream.saw_en_export {
        return Err(AppError::InvalidInput(
            "ENEX 檔案格式解析失敗（找不到 <en-export> 標籤）".into(),
        ));
    }

    state.trigger_sync_soon();
    on_progress(ImportProgressEvent {
        filename,
        notes_imported: report.notes_imported,
        attachments_imported: report.attachments_imported,
        percent: 100,
        stage: "done".into(),
    });

    Ok(report)
}

pub async fn import_enex_file(
    app: AppHandle,
    file_path: String,
    default_notebook_id: Option<String>,
    use_filename_as_notebook: bool,
) -> Result<EnexImportReport, AppError> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let app_emit = app.clone();
        import_enex_file_with_progress(
            &state,
            &file_path,
            default_notebook_id,
            use_filename_as_notebook,
            move |evt| {
                let _ = app_emit.emit("import-progress", evt);
            },
        )
    })
    .await
    .map_err(|e| AppError::Internal(format!("背景匯入工作失敗：{e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;

    #[test]
    fn md5_hex_matches_rfc1321_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
    }

    #[test]
    fn parse_enex_timestamp_supports_compact_utc_and_iso() {
        assert_eq!(
            parse_enex_timestamp("20240315T093045Z").as_deref(),
            Some("2024-03-15T09:30:45+00:00")
        );
        assert_eq!(
            parse_enex_timestamp("2024-03-15T09:30:45.000Z").as_deref(),
            Some("2024-03-15T09:30:45+00:00")
        );
        assert_eq!(parse_enex_timestamp("20241301T000000Z"), None);
        assert_eq!(parse_enex_timestamp("invalid"), None);
    }

    #[test]
    fn stream_importer_handles_quoted_bom_cdata_note_tag_and_attachments() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open_in_memory().unwrap();
        let attachments_dir = tmp.path().join("attachments");
        fs::create_dir_all(&attachments_dir).unwrap();
        let state = AppState::new(db, attachments_dir);

        let png_bytes: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4];
        let png_md5 = md5_hex(&png_bytes);
        let png_sha256 = sha256_hex(&png_bytes).to_lowercase();
        let png_b64 = STANDARD.encode(&png_bytes);

        let doc_bytes: Vec<u8> = b"hello pdf".to_vec();
        let doc_md5 = md5_hex(&doc_bytes);
        let doc_b64 = STANDARD.encode(&doc_bytes);

        // Includes UTF-8 BOM, fake `</note>` and `<title>` inside CDATA, todo items, invalid base64 resource
        let xml = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<en-export export-date=\"20240501T000000Z\" application=\"Evernote\">
  <note>
    <title>第一篇 &amp; 測試筆記</title>
    <created>20231001T080000Z</created>
    <updated>20240102T123456Z</updated>
    <tag> BL小說 </tag>
    <tag>收藏</tag>
    <note-attributes>
      <source-url>https://example.com/post/1</source-url>
    </note-attributes>
    <content><![CDATA[<?xml version=\"1.0\" encoding=\"UTF-8\"?><!DOCTYPE en-note SYSTEM \"http://xml.evernote.com/pub/enml2.dtd\"><en-note><p>注意裡面有 literal </note> 和 <title>假標題</title></p><p><en-todo checked=\"true\"/>完成項目</p><p><en-todo checked=\"false\"/>待辦項目</p><en-media hash=\"{png_md5}\" type=\"image/png\" /><en-media hash=\"{doc_md5}\" type=\"application/pdf\" /><script>alert(1)</script></en-note>]]></content>
    <resource>
      <data encoding=\"base64\">
        {png_b64}
      </data>
      <mime>image/png</mime>
      <resource-attributes><file-name>cover.png</file-name></resource-attributes>
    </resource>
    <resource>
      <data encoding=\"base64\">{doc_b64}</data>
      <mime>application/pdf</mime>
      <resource-attributes><file-name>guide.pdf</file-name></resource-attributes>
    </resource>
    <resource>
      <data encoding=\"base64\">!!!not-valid-b64!!!</data>
      <mime>image/png</mime>
    </resource>
  </note>
  <note>
    <title>第二篇純文字</title>
    <content>&lt;en-note&gt;&lt;p&gt;沒有圖片的筆記&lt;/p&gt;&lt;/en-note&gt;</content>
  </note>
</en-export>"
        );

        let enex_path = tmp.path().join("BL文章 (97 則記事).enex");
        fs::write(&enex_path, xml.as_bytes()).unwrap();
        let quoted_path = format!("\"{}\"", enex_path.display());

        let mut progress_events = Vec::new();
        let report = import_enex_file_with_progress(&state, &quoted_path, None, true, |evt| {
            progress_events.push(evt);
        })
        .unwrap();

        assert_eq!(report.notebooks_imported, 1);
        assert_eq!(report.tags_imported, 2);
        assert_eq!(report.notes_imported, 2);
        assert_eq!(report.attachments_imported, 2);
        assert_eq!(report.skipped_duplicates, 0);

        assert!(progress_events.len() >= 3);
        assert_eq!(progress_events.last().unwrap().percent, 100);
        assert_eq!(progress_events.last().unwrap().notes_imported, 2);

        {
            let db = state.db.lock().unwrap();
            let nbs = db.list_notebooks().unwrap();
            assert_eq!(nbs.len(), 1);
            assert_eq!(nbs[0].name, "BL文章 (97 則記事)");

            let notes = db.list_notes(Default::default()).unwrap();
            assert_eq!(notes.len(), 2);

            let first_summary = notes
                .iter()
                .find(|n| n.title == "第一篇 & 測試筆記")
                .unwrap();
            let first = db.get_note(&first_summary.id).unwrap();
            assert_eq!(first.source_url.as_deref(), Some("https://example.com/post/1"));
            assert_eq!(first.created_at, "2023-10-01T08:00:00+00:00");
            assert_eq!(first.updated_at, "2024-01-02T12:34:56+00:00");
            assert_eq!(first.notebook_id.as_deref(), Some(nbs[0].id.as_str()));
            assert!(!first.content_html.contains("<script"));
            assert!(first
                .content_html
                .contains(&format!("mynote-media://localhost/{png_sha256}")));
            assert!(first.content_html.contains("📎 附件：guide.pdf"));
            assert!(first.content_html.contains("☑ 完成項目"));
            assert!(first.content_html.contains("☐ 待辦項目"));

            let tag_names: Vec<&str> = first.tags.iter().map(|t| t.name.as_str()).collect();
            assert!(tag_names.contains(&"BL小說"));
            assert!(tag_names.contains(&"收藏"));

            let atts = db.list_note_attachments(&first.id).unwrap();
            assert_eq!(atts.len(), 2);
        }

        // Re-importing should reuse existing notebook & skip duplicate note with <created>
        let second_report =
            import_enex_file_with_progress(&state, &quoted_path, None, true, |_| {}).unwrap();
        assert_eq!(second_report.notebooks_imported, 0);
        assert_eq!(second_report.skipped_duplicates, 1);
        assert_eq!(second_report.notes_imported, 1);

        // Verify idempotent mixed-case tag creation does not error
        let (existing_tag, created) = {
            let mut db = state.db.lock().unwrap();
            db.get_or_create_tag("bl小說").unwrap()
        };
        assert!(!created);
        assert_eq!(existing_tag.name, "BL小說");
    }

    #[test]
    fn stream_importer_appends_unreferenced_image_resources_inline() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open_in_memory().unwrap();
        let attachments_dir = tmp.path().join("attachments");
        fs::create_dir_all(&attachments_dir).unwrap();
        let state = AppState::new(db, attachments_dir);

        let extra_png = b"\x89PNG\r\n\x1a\nunreferenced-img";
        let extra_sha = sha256_hex(extra_png).to_lowercase();
        let extra_b64 = STANDARD.encode(extra_png);

        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<en-export>
  <note>
    <title>圖片未引用筆記</title>
    <content><![CDATA[<en-note><p>只有文字沒有 en-media</p></en-note>]]></content>
    <resource>
      <data encoding=\"base64\">{extra_b64}</data>
      <mime>image/png</mime>
      <resource-attributes><file-name>orphan.png</file-name></resource-attributes>
    </resource>
  </note>
</en-export>"
        );
        let enex_path = tmp.path().join("unreferenced.enex");
        fs::write(&enex_path, xml.as_bytes()).unwrap();

        let report = import_enex_file_with_progress(
            &state,
            &enex_path.to_string_lossy(),
            None,
            true,
            |_| {},
        )
        .unwrap();
        assert_eq!(report.notes_imported, 1);
        assert_eq!(report.attachments_imported, 1);

        let db = state.db.lock().unwrap();
        let notes = db.list_notes(Default::default()).unwrap();
        let note = db.get_note(&notes[0].id).unwrap();
        assert!(note
            .content_html
            .contains(&format!("mynote-media://localhost/{extra_sha}")));
        assert!(note.content_html.contains("alt=\"orphan.png\""));
    }
}
