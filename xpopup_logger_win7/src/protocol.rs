use windows_sys::Win32::Globalization::MultiByteToWideChar;

pub const XPOPUP_HEADER_PREFIX: &[u8] = b"X-PopUp Data[";
pub const BIN_BLOCK_FIXED: usize = 1812;

const OFF_RTF_PTR: usize = 0x16;
const OFF_RTF_LEN: usize = 0x26;
const OFF_SENDER_CN: usize = 0x124;
const OFF_SENDER_NICK: usize = 0x149;
const OFF_SENDER_IP: usize = 0x243;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ParsedMessage {
    pub direction: String, // "IN" or "OUT"
    pub local_ip: String,
    pub peer_ip: String,
    pub sender_nick: String,
    pub sender_cn: String,
    pub sender_ip: String,
    pub msg_type: String, // "TEXT", "IMAGE", "FILE"
    pub body_text: String,
    pub images: Vec<(String, Vec<u8>)>,
    pub raw_size: usize,
    pub dedup_key: String,
}

#[derive(Debug, Clone)]
pub struct BlobInfo {
    pub sender_cn: String,
    pub sender_nick: String,
    pub sender_ip: String,
    pub body_text: String,
    pub images: Vec<(String, Vec<u8>)>,
}

fn fnv1a_hex(parts: &[&[u8]]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for part in parts {
        for &b in *part {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    format!("{:016x}", hash)
}

fn decode_cp949(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    unsafe {
        let needed = MultiByteToWideChar(
            949,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            std::ptr::null_mut(),
            0,
        );
        if needed <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(
            949,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            wide.as_mut_ptr(),
            needed,
        );
        if written <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        String::from_utf16_lossy(&wide[..written as usize])
    }
}

fn read_lp(bin_block: &[u8], offset: usize, is_cp949: bool) -> String {
    if offset >= bin_block.len() {
        return String::new();
    }
    let len = bin_block[offset] as usize;
    let end = (offset + 1 + len).min(bin_block.len());
    let mut raw = &bin_block[offset + 1..end];
    if let Some(nul_pos) = raw.iter().position(|&b| b == 0) {
        raw = &raw[..nul_pos];
    }
    if is_cp949 {
        decode_cp949(raw).trim().to_string()
    } else {
        String::from_utf8_lossy(raw).trim().to_string()
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if needle.is_empty() || start + needle.len() > haystack.len() {
        return None;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| start + p)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_hex_bytes(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() / 2);
    let mut hi: Option<u8> = None;
    for &b in src {
        if let Some(v) = hex_val(b) {
            match hi {
                None => hi = Some(v),
                Some(h) => {
                    out.push((h << 4) | v);
                    hi = None;
                }
            }
        }
    }
    out
}

fn wrap_dib_as_bmp(dib: &[u8]) -> Vec<u8> {
    if dib.len() < 40 || &dib[..2] == b"BM" {
        return dib.to_vec();
    }
    let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]);
    let bpp = u16::from_le_bytes([dib[14], dib[15]]);
    let mut clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]);
    if clr_used == 0 && bpp <= 8 {
        clr_used = 1u32 << bpp;
    }
    let pixel_offset = 14u32
        .saturating_add(header_size)
        .saturating_add(clr_used.saturating_mul(4));
    let file_size = 14u32.saturating_add(dib.len() as u32);

    let mut out = Vec::with_capacity(14 + dib.len());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&pixel_offset.to_le_bytes());
    out.extend_from_slice(dib);
    out
}

fn is_skip_destination(word: &str) -> bool {
    matches!(
        word,
        "fonttbl"
            | "colortbl"
            | "stylesheet"
            | "info"
            | "listtable"
            | "listoverridetable"
            | "revtbl"
            | "header"
            | "footer"
            | "headerl"
            | "headerr"
            | "headerf"
            | "footerl"
            | "footerr"
            | "footerf"
            | "fldinst"
            | "objclass"
            | "objdata"
            | "themedata"
            | "colorschememapping"
            | "datastore"
            | "latentstyles"
            | "mmathPr"
    )
}

struct RtfState {
    uc: usize,
    skip: bool,
    in_pict: bool,
    pict_ext: &'static str,
    pict_hex: Vec<u8>,
}

pub fn decode_rtf_to_text(rtf_bytes: &[u8]) -> (String, Vec<(String, Vec<u8>)>) {
    let mut end = rtf_bytes.len();
    while end > 0 && rtf_bytes[end - 1] == 0 {
        end -= 1;
    }
    let data = &rtf_bytes[..end];
    let n = data.len();
    if n == 0 {
        return (String::new(), Vec::new());
    }

    let mut out = String::new();
    let mut byte_buf: Vec<u8> = Vec::new();
    let mut images: Vec<(String, Vec<u8>)> = Vec::new();
    let mut stack: Vec<RtfState> = Vec::new();

    let mut uc: usize = 1;
    let mut skip = false;
    let mut in_pict = false;
    let mut pict_ext: &'static str = ".bin";
    let mut pict_hex: Vec<u8> = Vec::new();
    let mut ignorable_next = false;
    let mut skip_chars: usize = 0;
    let mut saw_ole_object = false;

    let flush_bytes = |buf: &mut Vec<u8>, out: &mut String| {
        if !buf.is_empty() {
            out.push_str(&decode_cp949(buf));
            buf.clear();
        }
    };

    let mut i = 0;
    while i < n {
        let ch = data[i];

        if ch == b'{' {
            flush_bytes(&mut byte_buf, &mut out);
            let saved_hex = if in_pict {
                std::mem::take(&mut pict_hex)
            } else {
                Vec::new()
            };
            stack.push(RtfState {
                uc,
                skip,
                in_pict,
                pict_ext,
                pict_hex: saved_hex,
            });
            ignorable_next = false;
            i += 1;
            continue;
        }

        if ch == b'}' {
            flush_bytes(&mut byte_buf, &mut out);
            if in_pict && !pict_hex.is_empty() {
                let raw = decode_hex_bytes(&pict_hex);
                if raw.len() >= 4 {
                    let final_img = if pict_ext == ".bmp" {
                        wrap_dib_as_bmp(&raw)
                    } else {
                        raw
                    };
                    images.push((pict_ext.to_string(), final_img));
                }
            }
            if let Some(prev) = stack.pop() {
                uc = prev.uc;
                skip = prev.skip;
                in_pict = prev.in_pict;
                pict_ext = prev.pict_ext;
                pict_hex = prev.pict_hex;
            } else {
                skip = false;
                in_pict = false;
                pict_ext = ".bin";
                pict_hex.clear();
            }
            ignorable_next = false;
            i += 1;
            continue;
        }

        if ch == b'\r' || ch == b'\n' {
            i += 1;
            continue;
        }

        if ch == b'\\' {
            i += 1;
            if i >= n {
                break;
            }
            let nxt = data[i];

            if nxt == b'*' {
                ignorable_next = true;
                i += 1;
                continue;
            }

            if nxt == b'\'' && i + 2 < n {
                let h1 = hex_val(data[i + 1]);
                let h2 = hex_val(data[i + 2]);
                i += 3;
                if skip_chars > 0 {
                    skip_chars -= 1;
                } else if !skip && !in_pict {
                    if let (Some(a), Some(b)) = (h1, h2) {
                        byte_buf.push((a << 4) | b);
                    }
                }
                ignorable_next = false;
                continue;
            }

            if nxt == b'\\' || nxt == b'{' || nxt == b'}' {
                i += 1;
                if skip_chars > 0 {
                    skip_chars -= 1;
                } else if !skip && !in_pict {
                    byte_buf.push(nxt);
                }
                ignorable_next = false;
                continue;
            }

            if nxt == b'~' {
                i += 1;
                if !skip && !in_pict {
                    byte_buf.push(b' ');
                }
                ignorable_next = false;
                continue;
            }

            if nxt == b'_' {
                i += 1;
                if !skip && !in_pict {
                    byte_buf.push(b'-');
                }
                ignorable_next = false;
                continue;
            }

            if nxt == b'\r' || nxt == b'\n' {
                i += 1;
                if !skip && !in_pict {
                    flush_bytes(&mut byte_buf, &mut out);
                    out.push('\n');
                }
                ignorable_next = false;
                continue;
            }

            if nxt.is_ascii_alphabetic() {
                let start = i;
                while i < n && data[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word = std::str::from_utf8(&data[start..i]).unwrap_or("");

                let num_start = i;
                if i < n && (data[i] == b'-' || data[i].is_ascii_digit()) {
                    if data[i] == b'-' {
                        i += 1;
                    }
                    while i < n && data[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let num_str = std::str::from_utf8(&data[num_start..i]).unwrap_or("");

                if i < n && data[i] == b' ' {
                    i += 1;
                }

                if word == "pict" {
                    in_pict = true;
                    skip = false;
                    pict_ext = ".bin";
                    pict_hex.clear();
                    ignorable_next = false;
                    continue;
                }

                if word == "object" {
                    saw_ole_object = true;
                }

                if in_pict {
                    match word {
                        "pngblip" => pict_ext = ".png",
                        "jpegblip" => pict_ext = ".jpg",
                        "dibitmap" | "wbitmap" => pict_ext = ".bmp",
                        "emfblip" => pict_ext = ".emf",
                        "wmetafile" => pict_ext = ".wmf",
                        _ => {}
                    }
                    ignorable_next = false;
                    continue;
                }

                if ignorable_next || is_skip_destination(word) {
                    skip = true;
                    ignorable_next = false;
                    continue;
                }
                ignorable_next = false;

                if skip {
                    continue;
                }

                match word {
                    "par" | "line" => {
                        flush_bytes(&mut byte_buf, &mut out);
                        out.push('\n');
                    }
                    "tab" => {
                        flush_bytes(&mut byte_buf, &mut out);
                        out.push('\t');
                    }
                    "uc" => {
                        if let Ok(v) = num_str.parse::<isize>() {
                            uc = v.max(0) as usize;
                        }
                    }
                    "u" => {
                        if let Ok(mut code) = num_str.parse::<i32>() {
                            if code < 0 {
                                code += 65536;
                            }
                            if let Some(c) = char::from_u32(code as u32) {
                                flush_bytes(&mut byte_buf, &mut out);
                                out.push(c);
                                skip_chars = uc;
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }

            i += 1;
            ignorable_next = false;
            continue;
        }

        if in_pict {
            let start = i;
            while i < n && data[i] != b'{' && data[i] != b'}' && data[i] != b'\\' {
                i += 1;
            }
            pict_hex.extend_from_slice(&data[start..i]);
            continue;
        }

        if skip {
            i += 1;
            continue;
        }

        if skip_chars > 0 {
            skip_chars -= 1;
            i += 1;
            continue;
        }

        byte_buf.push(ch);
        i += 1;
    }

    flush_bytes(&mut byte_buf, &mut out);

    let mut lines: Vec<&str> = out.lines().map(|l| l.trim_end()).collect();
    while lines.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        lines.pop();
    }
    let mut cleaned = lines.join("\n");
    if cleaned.is_empty() && saw_ole_object && images.is_empty() {
        cleaned = "[첨부 개체/이미지]".to_string();
    }
    (cleaned, images)
}

pub fn parse_xpopup_blob(blob: &[u8]) -> Option<BlobInfo> {
    if !blob.starts_with(XPOPUP_HEADER_PREFIX) {
        return None;
    }
    let first_crlf = find_subslice(blob, b"\r\n", 0)?;
    let second_crlf = find_subslice(blob, b"\r\n", first_crlf + 2)?;
    let hdr_end = second_crlf + 2;

    if blob.len() < hdr_end + BIN_BLOCK_FIXED {
        let rtf_idx = find_subslice(blob, b"{\\rtf", hdr_end)?;
        let (body_text, images) = decode_rtf_to_text(&blob[rtf_idx..]);
        return Some(BlobInfo {
            sender_cn: String::new(),
            sender_nick: String::new(),
            sender_ip: String::new(),
            body_text,
            images,
        });
    }

    let bin_block = &blob[hdr_end..hdr_end + BIN_BLOCK_FIXED];
    let rtf_ptr = u16::from_le_bytes([bin_block[OFF_RTF_PTR], bin_block[OFF_RTF_PTR + 1]]) as usize;
    let rtf_len = u16::from_le_bytes([bin_block[OFF_RTF_LEN], bin_block[OFF_RTF_LEN + 1]]) as usize;

    let sender_cn = read_lp(bin_block, OFF_SENDER_CN, false);
    let sender_nick = read_lp(bin_block, OFF_SENDER_NICK, true);
    let sender_ip = read_lp(bin_block, OFF_SENDER_IP, false);

    let rtf_slice = if rtf_ptr >= hdr_end
        && rtf_ptr + 5 <= blob.len()
        && &blob[rtf_ptr..rtf_ptr + 5] == b"{\\rtf"
    {
        if rtf_len > 0 && rtf_ptr + rtf_len <= blob.len() {
            &blob[rtf_ptr..rtf_ptr + rtf_len]
        } else {
            &blob[rtf_ptr..]
        }
    } else if let Some(idx) = find_subslice(blob, b"{\\rtf", hdr_end) {
        &blob[idx..]
    } else {
        b""
    };

    let (body_text, images) = decode_rtf_to_text(rtf_slice);
    Some(BlobInfo {
        sender_cn,
        sender_nick,
        sender_ip,
        body_text,
        images,
    })
}

fn parse_file_meta_line(line: &[u8]) -> Option<(usize, String)> {
    // "<size>,0,0,<filename>,<mode>,<date>,"
    let mut parts = line.split(|&b| b == b',');
    let p0 = std::str::from_utf8(parts.next()?).ok()?;
    let size: usize = p0.parse().ok()?;
    let _p1: usize = std::str::from_utf8(parts.next()?).ok()?.parse().ok()?;
    let _p2: usize = std::str::from_utf8(parts.next()?).ok()?.parse().ok()?;
    let fname_raw = parts.next()?;
    let _mode = parts.next()?;
    let _date = parts.next()?;
    let filename = decode_cp949(fname_raw).trim().to_string();
    Some((size, filename))
}

fn parse_chunk_header(line: &[u8]) -> Option<(usize, usize)> {
    let comma = line.iter().position(|&b| b == b',')?;
    let a = std::str::from_utf8(&line[..comma]).ok()?.parse().ok()?;
    let b = std::str::from_utf8(&line[comma + 1..]).ok()?.parse().ok()?;
    Some((a, b))
}

#[derive(Default)]
struct MsgMeta {
    sender_ip: String,
    sender_nick: String,
    sender_cn: String,
}

fn parse_msg_meta(line: &[u8]) -> MsgMeta {
    let parts: Vec<&[u8]> = line.split(|&b| b == 0x02).collect();
    let mut m = MsgMeta::default();
    if parts.len() > 11 {
        m.sender_ip = String::from_utf8_lossy(parts[11]).trim().to_string();
    }
    if parts.len() > 12 {
        m.sender_nick = decode_cp949(parts[12]).trim().to_string();
    }
    if parts.len() > 13 {
        m.sender_cn = String::from_utf8_lossy(parts[13]).trim().to_string();
    }
    if m.sender_nick.is_empty() && parts.len() > 23 && !parts[23].is_empty() {
        let raw = decode_hex_bytes(parts[23]);
        if let Ok(s) = String::from_utf8(raw) {
            m.sender_nick = s.trim().to_string();
        }
    }
    m
}

pub fn stream_is_complete(stream: &[u8]) -> bool {
    if stream.is_empty() {
        return false;
    }
    if find_subslice(stream, b"sendend\r\n", 0).is_some() {
        return true;
    }
    let Some(mut cursor) = find_subslice(stream, b"sendfile\r\n", 0) else {
        return false;
    };
    let mut expected_size: usize = 0;
    while let Some(nl) = find_subslice(stream, b"\r\n", cursor) {
        let line = &stream[cursor..nl];
        cursor = nl + 2;
        if let Some((sz, _)) = parse_file_meta_line(line) {
            expected_size = sz;
            continue;
        }
        if expected_size > 0 {
            if let Some((chunk_len, total_len)) = parse_chunk_header(line) {
                let need = expected_size.max(total_len);
                if chunk_len >= expected_size && stream.len() >= cursor + expected_size {
                    return true;
                }
                let mut got = 0usize;
                let mut c = cursor - (line.len() + 2);
                while got < need {
                    let Some(nl2) = find_subslice(stream, b"\r\n", c) else {
                        return false;
                    };
                    let Some((clen, _)) = parse_chunk_header(&stream[c..nl2]) else {
                        return false;
                    };
                    c = nl2 + 2;
                    if stream.len() < c + clen {
                        return false;
                    }
                    got += clen;
                    c += clen;
                }
                return got >= expected_size;
            }
        }
    }
    false
}

pub fn parse_xpopup_stream(
    stream: &[u8],
    src_ip: &str,
    dst_ip: &str,
    local_ip: &str,
) -> Vec<ParsedMessage> {
    if stream.is_empty() {
        return Vec::new();
    }
    let (direction, peer_ip) = if src_ip == local_ip {
        ("OUT", dst_ip)
    } else if dst_ip == local_ip {
        ("IN", src_ip)
    } else {
        return Vec::new();
    };

    let mut messages = Vec::new();
    let n = stream.len();
    let mut cursor = 0usize;

    let mut expected_size: Option<usize> = None;
    let mut filename = String::new();
    let mut msg_meta = MsgMeta::default();
    let mut is_xmsg_control = false;

    while cursor < n {
        let Some(nl) = find_subslice(stream, b"\r\n", cursor) else {
            break;
        };
        let line = &stream[cursor..nl];
        cursor = nl + 2;

        if line.is_empty() {
            continue;
        }
        if line == b"sendfile" || line == b"sendend" {
            expected_size = None;
            filename.clear();
            msg_meta = MsgMeta::default();
            is_xmsg_control = false;
            continue;
        }
        if line.starts_with(b"MSG\x02") {
            msg_meta = parse_msg_meta(line);
            is_xmsg_control = false;
            continue;
        }
        if line.starts_with(b"XMSG\x02") {
            is_xmsg_control = true;
            continue;
        }
        if let Some((sz, fname)) = parse_file_meta_line(line) {
            expected_size = Some(sz);
            filename = fname;
            continue;
        }

        if let Some(exp_sz) = expected_size {
            if let Some((chunk_len, _)) = parse_chunk_header(line) {
                let mut payload = Vec::with_capacity(exp_sz.min(1024 * 1024));
                let first_take = chunk_len.min(n - cursor);
                payload.extend_from_slice(&stream[cursor..cursor + first_take]);
                cursor += first_take;

                while payload.len() < exp_sz && cursor < n {
                    let Some(nl2) = find_subslice(stream, b"\r\n", cursor) else {
                        break;
                    };
                    let Some((clen, _)) = parse_chunk_header(&stream[cursor..nl2]) else {
                        break;
                    };
                    cursor = nl2 + 2;
                    let take = clen.min(n - cursor);
                    payload.extend_from_slice(&stream[cursor..cursor + take]);
                    cursor += take;
                }

                if is_xmsg_control || payload.starts_with(b"SMP\x02") {
                    expected_size = None;
                    continue;
                }

                let dedup_key = fnv1a_hex(&[
                    direction.as_bytes(),
                    b"|",
                    src_ip.as_bytes(),
                    b"|",
                    dst_ip.as_bytes(),
                    b"|",
                    &payload,
                ]);

                if payload.starts_with(XPOPUP_HEADER_PREFIX) {
                    if let Some(blob_info) = parse_xpopup_blob(&payload) {
                        let sender_nick = if !msg_meta.sender_nick.is_empty() {
                            msg_meta.sender_nick.clone()
                        } else {
                            blob_info.sender_nick
                        };
                        let sender_cn = if !msg_meta.sender_cn.is_empty() {
                            msg_meta.sender_cn.clone()
                        } else {
                            blob_info.sender_cn
                        };
                        let sender_ip = if !msg_meta.sender_ip.is_empty() {
                            msg_meta.sender_ip.clone()
                        } else if !blob_info.sender_ip.is_empty() {
                            blob_info.sender_ip
                        } else {
                            src_ip.to_string()
                        };

                        let (msg_type, body_text) = if !blob_info.images.is_empty() {
                            let bt = if blob_info.body_text.is_empty() {
                                format!("[이미지 {}장]", blob_info.images.len())
                            } else {
                                blob_info.body_text
                            };
                            ("IMAGE".to_string(), bt)
                        } else {
                            ("TEXT".to_string(), blob_info.body_text)
                        };

                        messages.push(ParsedMessage {
                            direction: direction.to_string(),
                            local_ip: local_ip.to_string(),
                            peer_ip: peer_ip.to_string(),
                            sender_nick,
                            sender_cn,
                            sender_ip,
                            msg_type,
                            body_text,
                            images: blob_info.images,
                            raw_size: payload.len(),
                            dedup_key,
                        });
                    }
                } else if !filename.is_empty() && filename != "_nextid$$$" {
                    let size_kb = payload.len() as f64 / 1024.0;
                    messages.push(ParsedMessage {
                        direction: direction.to_string(),
                        local_ip: local_ip.to_string(),
                        peer_ip: peer_ip.to_string(),
                        sender_nick: msg_meta.sender_nick.clone(),
                        sender_cn: msg_meta.sender_cn.clone(),
                        sender_ip: if msg_meta.sender_ip.is_empty() {
                            src_ip.to_string()
                        } else {
                            msg_meta.sender_ip.clone()
                        },
                        msg_type: "FILE".to_string(),
                        body_text: format!("[파일 전송] {} ({:.1} KB)", filename, size_kb),
                        images: Vec::new(),
                        raw_size: payload.len(),
                        dedup_key,
                    });
                }

                expected_size = None;
            }
        }
    }

    messages
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn s2_blob_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("rawcap_20260218_213734_983527_S2_blob.bin")
    }

    #[test]
    fn test_decode_rtf_cp949_and_newlines() {
        let rtf = concat!(
            r"{\rtf1\ansi\ansicpg949\deff0",
            r"{\fonttbl{\f0\fnil\fcharset129 \'b1\'bc\'b8\'b2\'c3\'bc;}}",
            "\r\n",
            r"\viewkind4\uc1\pard\lang1042\f0\fs18 ",
            r"\'be\'c8\'b3\'e7\'c7\'cf\'bc\'bc\'bf\'e4\par",
            "\r\n",
            r"Line 2 \{braces\} & \\slash\par",
            "\r\n",
            r"\pard\par",
            "\r\n}"
        );
        let (text, imgs) = decode_rtf_to_text(rtf.as_bytes());
        assert_eq!(text, "안녕하세요\nLine 2 {braces} & \\slash");
        assert!(imgs.is_empty());
    }

    #[test]
    fn test_decode_rtf_pict_png() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        let hex: String = png.iter().map(|b| format!("{:02x}", b)).collect();
        let rtf = format!(
            "{{\\rtf1\\ansi{{\\fonttbl{{\\f0 Arial;}}}}Hello {{\\pict\\pngblip {}}} world\\par}}",
            hex
        );
        let (text, imgs) = decode_rtf_to_text(rtf.as_bytes());
        assert_eq!(text, "Hello  world");
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0].0, ".png");
        assert_eq!(imgs[0].1, png);
    }

    #[test]
    fn test_parse_real_s2_blob() {
        let blob = std::fs::read(s2_blob_path()).expect("S2 blob exists");
        let parsed = parse_xpopup_blob(&blob).expect("blob parsed");
        assert_eq!(parsed.sender_nick, "5진료실");
        assert_eq!(parsed.sender_cn, "DR5JOO");
        assert_eq!(parsed.sender_ip, "192.168.0.125");
        assert_eq!(parsed.body_text, "1234test테스트");
        assert!(parsed.images.is_empty());
    }

    #[test]
    fn test_ignore_smp_stream() {
        let smp = b"SMP\x02*7525\x02B425\x02\x00\x00\x00";
        let mut stream = Vec::new();
        stream.extend_from_slice(b"\r\n\r\nsendfile\r\n");
        stream.extend_from_slice(format!("multfileinfo,1,{},1000000\r\nNULL\r\n", smp.len()).as_bytes());
        stream.extend_from_slice(format!("{},0,0,_nextid$$$,MEMORY,20060224,\r\n", smp.len()).as_bytes());
        stream.extend_from_slice(b"XMSG\x027525\r\n");
        stream.extend_from_slice(format!("{},{}\r\n", smp.len(), smp.len()).as_bytes());
        stream.extend_from_slice(smp);
        stream.extend_from_slice(b"sendend\r\n");

        let msgs = parse_xpopup_stream(&stream, "192.168.0.50", "192.168.0.125", "192.168.0.50");
        assert!(msgs.is_empty());
    }
}
