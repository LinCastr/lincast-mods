//! Downloads to disk: every file goes through here. A download that stops halfway continues
//! from where it was, and nothing is used before its size (and hash, when known) is checked.

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(concat!("lin-mods/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build()
}

/// The user paused or cancelled it. What arrived so far stays in the `.part` file.
#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", tr!("the download was stopped", "o download foi interrompido"))
    }
}

impl std::error::Error for Stopped {}

/// What the site says about the file, to compare with what arrived.
#[derive(Debug, Clone, Default)]
pub struct Expected {
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub sha512: Option<String>,
    /// For sites that say nothing better.
    pub md5: Option<String>,
}

pub fn part(to: &Path) -> PathBuf {
    let mut p = to.as_os_str().to_os_string();
    p.push(".part");
    p.into()
}

/// Downloads `url` to `to`. `go_on` is asked on every block: false stops with `Stopped`.
/// When the connection drops or the server is busy it tries again, from where it was.
/// Errors never carry the address, which can have a key.
pub fn file(url: &str, to: &Path, want: &Expected, go_on: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    for wait in WAITS {
        let mut passing = false;
        match once(url, to, want, go_on, progress, &mut passing) {
            Err(e) if passing => crate::log::line(&format!("download: {e:#}; trying again")),
            r => return r,
        }
        let start = Instant::now();
        while start.elapsed() < wait {
            if !go_on() {
                return Err(Stopped.into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    once(url, to, want, go_on, progress, &mut false)
}

/// Before the second and the third try.
const WAITS: [Duration; 2] = if cfg!(debug_assertions) { [Duration::ZERO; 2] } else { [Duration::from_secs(2), Duration::from_secs(8)] };

/// `passing`: it failed for something that may be over in a moment.
fn once(url: &str, to: &Path, want: &Expected, go_on: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64, u64), passing: &mut bool) -> Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = part(to);
    let have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    // More than the whole file: left over from something else.
    let have = if want.size.is_some_and(|s| have > s) { 0 } else { have };
    if have == 0 || want.size != Some(have) {
        let mut req = agent().get(url);
        if have > 0 {
            req = req.set("Range", &format!("bytes={have}-"));
        }
        let resp = match req.call() {
            // The server has nothing after what is here, or doesn't know this piece: start over.
            Err(ureq::Error::Status(416, _)) => {
                let _ = fs::remove_file(&part);
                agent().get(url).call()
            }
            r => r,
        };
        *passing = matches!(resp, Err(ureq::Error::Transport(_) | ureq::Error::Status(429 | 500..=599, _)));
        let resp = resp.map_err(|e| match e {
            ureq::Error::Status(code, _) => anyhow::anyhow!("HTTP {code}"),
            ureq::Error::Transport(t) => anyhow::anyhow!("{}", t.kind()),
        });
        let resp = resp.context(tr!("couldn't download the file", "falha ao baixar o arquivo"))?;
        let resumed = resp.status() == 206 && resp.header("Content-Range").is_some_and(|r| r.starts_with(&format!("bytes {have}-")));
        let mut done = if resumed { have } else { 0 };
        let length: Option<u64> = resp.header("Content-Length").and_then(|v| v.parse().ok());
        let total = want.size.or(length.map(|l| l + done)).unwrap_or(0);
        let mut out = fs::OpenOptions::new().create(true).write(true).append(resumed).truncate(!resumed).open(&part)?;
        let mut reader = resp.into_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let start = done;
        progress(done, total);
        loop {
            if !go_on() {
                return Err(Stopped.into());
            }
            let n = reader.read(&mut buf).inspect_err(|_| *passing = true).context(tr!("the connection dropped", "a conexão caiu"))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
            progress(done, total);
        }
        out.flush()?;
        if length.is_some_and(|l| done - start != l) {
            *passing = true;
            bail!("{}", tr!("the connection dropped", "a conexão caiu"));
        }
    }
    if let Err(e) = check(&part, to, want) {
        // Continuing from a bad piece would give the same bad file.
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    fs::rename(&part, to)?;
    Ok(())
}

/// Is what arrived the file the site announced? `name` tells its type.
fn check(part: &Path, name: &Path, want: &Expected) -> Result<()> {
    let damaged = || tr!("the file arrived damaged; download it again", "o arquivo chegou com defeito; baixe de novo");
    let len = fs::metadata(part)?.len();
    if len == 0 || want.size.is_some_and(|s| s != len) {
        bail!("{} ({len} B)", damaged());
    }
    if let Some(sum) = &want.sha256
        && sha256(part)? != sum.to_lowercase()
    {
        bail!("{} (SHA-256)", damaged());
    }
    if let Some(sum) = &want.sha512
        && digest::<sha2::Sha512>(part)? != sum.to_lowercase()
    {
        bail!("{} (SHA-512)", damaged());
    }
    if let Some(sum) = &want.md5
        && digest::<md5::Md5>(part)? != sum.to_lowercase()
    {
        bail!("{} (MD5)", damaged());
    }
    // The list of files is at the end of a zip: a cut file has none.
    let is_zip = name.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if is_zip && zip::ZipArchive::new(fs::File::open(part)?).is_err() {
        bail!("{} (zip)", damaged());
    }
    Ok(())
}

pub fn sha256(p: &Path) -> Result<String> {
    digest::<Sha256>(p)
}

fn digest<D: Digest>(p: &Path) -> Result<String> {
    let mut hash = D::new();
    let mut f = fs::File::open(p)?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        hash.update(&buf[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    const DATA: &[u8] = b"0123456789abcdefghij";

    /// Serves DATA, honouring Range, once per answer in `cut`: how many bytes it sends before
    /// closing the connection. Returns the address and the Range headers it got.
    fn serve(cut: Vec<usize>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let mut ranges = Vec::new();
            for n in cut {
                let (mut s, _) = l.accept().unwrap();
                let mut from = 0;
                let mut r = BufReader::new(s.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if let Some(v) = line.strip_prefix("Range: bytes=") {
                        from = v.trim().trim_end_matches('-').parse().unwrap();
                        ranges.push(v.trim().to_string());
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let body = &DATA[from..];
                let head = if from > 0 { format!("206 Partial Content\r\nContent-Range: bytes {from}-19/20") } else { "200 OK".into() };
                write!(s, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                s.write_all(&body[..n.min(body.len())]).unwrap();
            }
            ranges
        });
        (url, t)
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lin-mods-fetch-{name}-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_dropped_download_continues() {
        let d = dir("resume");
        let to = d.join("f.bin");
        let want = Expected { size: Some(20), ..Default::default() };
        let (url, t) = serve(vec![8, 20]);
        file(&url, &to, &want, &|| true, &mut |_, _| {}).unwrap();
        assert_eq!((fs::read(&to).unwrap().as_slice(), t.join().unwrap()), (DATA, vec!["8-".to_string()]));
        fs::remove_file(&to).unwrap();
        // It gives up after some tries, and goes on when asked again.
        let (url, t) = serve(vec![3, 3, 3, 20]);
        assert!(file(&url, &to, &want, &|| true, &mut |_, _| {}).is_err());
        assert!(!to.exists() && part(&to).exists());
        let mut seen = Vec::new();
        file(&url, &to, &want, &|| true, &mut |a, b| seen.push((a, b))).unwrap();
        assert_eq!(fs::read(&to).unwrap(), DATA);
        assert_eq!(t.join().unwrap(), ["3-", "6-", "9-"]);
        assert_eq!((seen[0], *seen.last().unwrap()), ((9, 20), (20, 20)));
        assert!(!part(&to).exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_wrong_file_is_not_kept() {
        let d = dir("bad");
        for (name, want) in [
            ("size.bin", Expected { size: Some(21), ..Default::default() }),
            ("hash.bin", Expected { sha256: Some("00".repeat(32)), ..Default::default() }),
            ("sum.bin", Expected { md5: Some("00".repeat(16)), ..Default::default() }),
            ("not.zip", Expected::default()),
        ] {
            let (url, t) = serve(vec![20]);
            let to = d.join(name);
            assert!(file(&url, &to, &want, &|| true, &mut |_, _| {}).is_err(), "{name}");
            assert!(!to.exists() && !part(&to).exists(), "{name}");
            t.join().unwrap();
        }
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn stopping_keeps_what_arrived() {
        let d = dir("stop");
        let to = d.join("f.bin");
        let (url, t) = serve(vec![20]);
        let e = file(&url, &to, &Expected::default(), &|| false, &mut |_, _| {}).unwrap_err();
        assert!(e.is::<Stopped>());
        assert!(!to.exists());
        t.join().unwrap();
        fs::remove_dir_all(d).unwrap();
    }
}
