//! A page the phone serves over the WLAN it has joined, which a computer
//! opens in its browser to look at internal storage and put files into it.
//! The phone's own recovery offers the same over adb and MTP; this needs
//! nothing on the computer but a browser, which is all some have.

use anyhow::{Context, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The port the page is served on: unprivileged, and one nothing else in a
/// recovery listens on. The settings page names it to the computer, so it is
/// kept beside the settings the pages hold.
pub use skyward_ui::app::WIRELESS_PORT as PORT;

/// What the page shows: the folder in internal storage it serves.
fn root() -> &'static Mutex<PathBuf> {
    static ROOT: OnceLock<Mutex<PathBuf>> = OnceLock::new();
    ROOT.get_or_init(|| Mutex::new(PathBuf::from("/sdcard")))
}

/// The page is served.
static SERVING: AtomicBool = AtomicBool::new(false);

/// Whether the page is served.
pub fn serving() -> bool {
    SERVING.load(Ordering::Relaxed)
}

/// Where the computer's address and the page's meet, as `192.168.5.60:8192`,
/// once the phone is on a network.
pub fn address() -> Option<String> {
    let ip = local_address()?;
    Some(format!("{ip}:{PORT}"))
}

/// Serve the page on `root`, and keep serving it until [`stop`].
pub fn start(at: PathBuf) -> Result<()> {
    if let Ok(mut held) = root().lock() {
        *held = at;
    }
    if SERVING.swap(true, Ordering::SeqCst) {
        skyward_sys::kmsg("the wireless page is already served")?;
        return Ok(());
    }
    let listener = TcpListener::bind(("0.0.0.0", PORT)).with_context(|| format!("bind the wireless page to port {PORT}"))?;
    let said = address().map_or(String::new(), |at| format!(" at {at}"));
    skyward_sys::kmsg(&format!("the wireless page is served{said}"))?;
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            std::thread::spawn(move || {
                let _ = attend(stream);
            });
        }
    });
    Ok(())
}

/// Stop serving the page. The port stays bound until the process ends, which
/// is enough: the page is served again only in a recovery that has just
/// started.
pub fn stop() -> Result<()> {
    if SERVING.swap(false, Ordering::SeqCst) {
        skyward_sys::kmsg("the wireless page is stopped")?;
    }
    Ok(())
}

/// The address of the phone on the network it is on, without sending
/// anything: connecting a datagram socket tells the kernel to choose one.
fn local_address() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect(("8.8.8.8", 80)).ok()?;
    let local = socket.local_addr().ok()?;
    let ip = local.ip();
    match ip.is_loopback() || ip.is_unspecified() {
        true => None,
        false => Some(ip.to_string()),
    }
}

/// Answer one request: the page, a folder in it, a file in it, or a file put
/// into it.
fn attend(stream: TcpStream) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return reply(stream, 400, "text/plain; charset=utf-8", "bad request".as_bytes());
    };
    let mut headers = Vec::new();
    loop {
        let mut head = String::new();
        if reader.read_line(&mut head)? == 0 {
            break;
        }
        if head.trim().is_empty() {
            break;
        }
        headers.push(head.trim_end().to_string());
    }
    let header = |name: &str| -> Option<String> {
        headers
            .iter()
            .find(|head| head.to_ascii_lowercase().starts_with(&format!("{}:", name.to_ascii_lowercase())))
            .map(|head| head[name.len() + 1..].trim().to_string())
    };
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target.to_string(), String::new()),
    };
    let rel = parameter(&query, "p").unwrap_or_default();
    let Some(dir) = resolve(&rel) else {
        return reply(stream, 403, "text/plain; charset=utf-8", "no such folder".as_bytes());
    };
    match (method, path.as_str()) {
        ("GET", "/") => {
            let body = listing(&dir, &rel);
            reply(stream, 200, "text/html; charset=utf-8", body.as_bytes())
        }
        ("GET", "/f") => {
            let Ok(file) = std::fs::read(&dir) else {
                return reply(stream, 404, "text/plain; charset=utf-8", "no such file".as_bytes());
            };
            let name = dir.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            reply_head(&stream, 200, "application/octet-stream", file.len() as u64, Some(&format!("attachment; filename=\"{name}\"")))?;
            (&stream).write_all(&file)?;
            Ok(())
        }
        ("POST", "/u") => {
            let length = header("content-length").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
            if length == 0 || length > 8 * 1024 * 1024 * 1024 {
                return reply(stream, 400, "text/plain; charset=utf-8", "no file".as_bytes());
            }
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body)?;
            let boundary = header("content-type").and_then(|kind| parameter(&kind, "boundary")).unwrap_or_default();
            let written = match multipart(&body, &boundary) {
                Some((name, data)) => {
                    let name = safe_name(&name);
                    let target = dir.join(&name);
                    std::fs::write(&target, data).with_context(|| format!("write {}", target.display()))?;
                    name
                }
                None => {
                    return reply(stream, 400, "text/plain; charset=utf-8", "no file".as_bytes());
                }
            };
            skyward_sys::kmsg(&format!("a file came over the wireless page: {written}"))?;
            let back = match rel.is_empty() {
                true => "/".to_string(),
                false => format!("/?p={}", encode(&rel)),
            };
            reply_head(&stream, 303, "text/plain; charset=utf-8", 0, Some(&format!("Location: {back}")))?;
            Ok(())
        }
        _ => reply(stream, 404, "text/plain; charset=utf-8", "nothing here".as_bytes()),
    }
}

/// The file `rel` names under the root the page serves, if it stays under
/// it and is one.
fn resolve(rel: &str) -> Option<PathBuf> {
    let root = root().lock().ok()?.clone();
    let mut path = root.clone();
    for part in rel.split('/').filter(|part| !part.is_empty()) {
        let part = Path::new(part);
        if part.components().any(|part| !matches!(part, Component::Normal(_))) {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

/// A name a file may be given in the folder it is put into.
fn safe_name(name: &str) -> String {
    let name = Path::new(name).file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    match name.is_empty() {
        true => "file".to_string(),
        false => name,
    }
}

/// `name`'s value in `query`, which is either a query string or a header
/// value holding `name=value` among its `;`-separated parts.
fn parameter(query: &str, name: &str) -> Option<String> {
    query
        .split(['&', ';'])
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim().trim_matches('"').to_string())
}

/// The name and the bytes of the file a `multipart/form-data` body carries.
fn multipart(body: &[u8], boundary: &str) -> Option<(String, Vec<u8>)> {
    if boundary.is_empty() {
        return None;
    }
    let mark = format!("--{boundary}");
    let mark = mark.as_bytes();
    let mut at = 0;
    while let Some(found) = find(body, mark, at) {
        let start = found + mark.len();
        // The part's headers end at the first empty line.
        let Some(end) = find(body, b"\r\n\r\n", start) else {
            return None;
        };
        let head = String::from_utf8_lossy(&body[start..end]).to_string();
        let data = end + 4;
        let Some(stop) = find(body, mark, data) else {
            return None;
        };
        // The line end before the next mark belongs to the mark.
        let stop = match stop.checked_sub(2) {
            Some(stop) if body.get(stop..stop + 2) == Some(b"\r\n") => stop,
            _ => stop,
        };
        if let Some(name) = head
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("content-disposition:"))
            .and_then(|line| parameter(line, "filename"))
        {
            return Some((name, body[data..stop].to_vec()));
        }
        at = found + mark.len();
    }
    None
}

/// Where `needle` next is in `hay` from `at`.
fn find(hay: &[u8], needle: &[u8], at: usize) -> Option<usize> {
    if at > hay.len() || needle.is_empty() {
        return None;
    }
    hay[at..].windows(needle.len()).position(|window| window == needle).map(|found| found + at)
}

/// The page itself: what the root holds, a form to put a file in it, and the
/// folders to go into.
fn listing(dir: &Path, rel: &str) -> String {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let meta = entry.metadata();
            let is_dir = meta.as_ref().map(|meta| meta.is_dir()).unwrap_or(false);
            let size = meta.map(|meta| meta.len()).unwrap_or(0);
            match is_dir {
                true => folders.push(name),
                false => files.push((name, size)),
            }
        }
    }
    folders.sort();
    files.sort();
    let up = match rel.is_empty() {
        true => String::new(),
        false => {
            let parent = rel.rsplit_once('/').map_or("", |(parent, _)| parent);
            format!("<a class=up href=\"/?p={}\">⬆ 上一层</a>", encode(parent))
        }
    };
    let mut rows = String::new();
    for name in &folders {
        let inner = match rel.is_empty() {
            true => name.clone(),
            false => format!("{rel}/{name}"),
        };
        rows.push_str(&format!(
            "<tr><td><a href=\"/?p={}\">📁 {}</a></td><td class=size></td><td></td></tr>",
            encode(&inner),
            escape(name)
        ));
    }
    for (name, size) in &files {
        let inner = match rel.is_empty() {
            true => name.clone(),
            false => format!("{rel}/{name}"),
        };
        rows.push_str(&format!(
            "<tr><td><a href=\"/f?p={}\">{}</a></td><td class=size>{}</td><td></td></tr>",
            encode(&inner),
            escape(name),
            human(*size)
        ));
    }
    if rows.is_empty() {
        rows.push_str("<tr><td class=empty colspan=3>这个文件夹是空的</td></tr>");
    }
    let where_ = match rel.is_empty() {
        true => "/".to_string(),
        false => format!("/{rel}"),
    };
    format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\">\
<title>Skyward 无线传输</title><style>\
body{{font:16px/1.5 system-ui,-apple-system,sans-serif;margin:0;padding:16px;background:#f5f5f7;color:#1c1c1e}}\
h1{{font-size:20px;margin:0 0 4px}}p.where{{color:#6b6b70;margin:0 0 16px;font-size:14px}}\
form{{background:#fff;border-radius:12px;padding:16px;margin:0 0 16px}}\
input[type=file]{{max-width:100%}}button{{margin-top:12px;padding:10px 18px;border:0;border-radius:10px;background:#0a84ff;color:#fff;font-size:15px}}\
table{{width:100%;border-collapse:collapse;background:#fff;border-radius:12px;overflow:hidden}}\
td{{padding:10px 14px;border-bottom:1px solid #ececf0;word-break:break-all}}\
tr:last-child td{{border-bottom:0}}a{{color:#0a84ff;text-decoration:none}}\
.size{{color:#8e8e93;text-align:right;white-space:nowrap;width:1%}}.empty{{color:#8e8e93;text-align:center}}\
.up{{display:inline-block;margin:0 0 12px}}\
</style>\
<h1>Skyward 无线传输</h1><p class=where>当前目录：{where_}</p>{up}\
<form method=post action=\"/u?p={}\" enctype=multipart/form-data\">\
<input type=file name=file multiple required><br><button type=submit>上传到这里</button></form>\
<table>{rows}</table>",
        encode(rel)
    )
}

/// How big `bytes` is, as the page says it.
fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut at = 0;
    while size >= 1024.0 && at + 1 < UNITS.len() {
        size /= 1024.0;
        at += 1;
    }
    match at {
        0 => format!("{bytes} B"),
        _ => format!("{size:.1} {}", UNITS[at]),
    }
}

/// What `text` says, with the characters a page reads as its own escaped.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// `text` with everything a URL may not carry written as `%xx`.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(*byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A whole reply, its head and its body.
fn reply(mut stream: TcpStream, code: u16, kind: &str, body: &[u8]) -> Result<()> {
    reply_head(&stream, code, kind, body.len() as u64, None)?;
    stream.write_all(body)?;
    Ok(())
}

/// A reply's head, without a body: a page's own bytes follow it, or nothing
/// does.
fn reply_head(mut stream: &TcpStream, code: u16, kind: &str, length: u64, extra: Option<&str>) -> Result<()> {
    let reason = match code {
        200 => "OK",
        303 => "See Other",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "OK",
    };
    let mut head = format!("HTTP/1.1 {code} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\n");
    if let Some(extra) = extra {
        head.push_str(extra);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    Ok(())
}
