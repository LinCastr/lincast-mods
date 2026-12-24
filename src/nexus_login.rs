//! Signing in to the Nexus in the browser, instead of pasting a key: the site's single
//! sign-on. It only works for applications the Nexus registered, which get a short name (the
//! "slug"); the release build carries it in LINMODS_NEXUS_APP. Without it the window offers
//! only the key.

use anyhow::{Context, Result, anyhow, bail};
use std::io::Read;
use std::time::{Duration, Instant};
use tungstenite::Message;

const SERVER: &str = "wss://sso.nexusmods.com";
/// How long the user has to accept on the site.
const PATIENCE: Duration = Duration::from_secs(300);

/// Server and slug. Test builds can use a server of their own ("ws://127.0.0.1:1234 slug").
fn app() -> Option<(String, String)> {
    if cfg!(debug_assertions)
        && let Ok(v) = std::env::var("LINMODS_NEXUS_SSO")
        && let Some((server, slug)) = v.split_once(' ')
    {
        return Some((server.into(), slug.into()));
    }
    option_env!("LINMODS_NEXUS_APP").filter(|s| !s.is_empty()).map(|s| (SERVER.into(), s.into()))
}

pub fn available() -> bool {
    app().is_some()
}

/// Random version 4 UUID, which names this sign-in.
fn uuid() -> Result<String> {
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

/// Opens the site's page through `open` and waits for the user to accept there. Returns the key.
pub fn run(open: impl FnOnce(&str)) -> Result<String> {
    let (server, slug) = app().context("no application name")?;
    let id = uuid()?;
    let (mut ws, _) = tungstenite::connect(&server).map_err(|e| anyhow!(e.to_string())).context(tr!("couldn't reach the Nexus", "falha ao falar com o Nexus"))?;
    match ws.get_ref() {
        tungstenite::stream::MaybeTlsStream::Plain(s) => s.set_read_timeout(Some(Duration::from_secs(20)))?,
        tungstenite::stream::MaybeTlsStream::Rustls(s) => s.sock.set_read_timeout(Some(Duration::from_secs(20)))?,
        _ => {}
    }
    ws.send(Message::text(serde_json::json!({"id": id, "token": null, "protocol": 2}).to_string()))?;
    let start = Instant::now();
    let mut open = Some(open);
    while start.elapsed() < PATIENCE {
        let msg = match ws.read() {
            Ok(m) => m,
            // Nobody accepted yet: a ping keeps the connection open.
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                ws.send(Message::Ping(Default::default()))?;
                continue;
            }
            Err(e) => return Err(anyhow!(e.to_string()).context(tr!("the Nexus closed the connection", "o Nexus fechou a conexão"))),
        };
        let Message::Text(text) = msg else { continue };
        let v: serde_json::Value = serde_json::from_str(&text)?;
        if v["success"] != true {
            bail!("{}", v["error"].as_str().unwrap_or("Nexus"));
        }
        if let Some(key) = v["data"]["api_key"].as_str() {
            let _ = ws.close(None);
            return Ok(key.to_string());
        }
        if v["data"]["connection_token"].is_string()
            && let Some(open) = open.take()
        {
            open(&format!("https://www.nexusmods.com/sso?id={id}&application={slug}"));
        }
    }
    bail!("{}", tr!("nobody accepted on the site; try again", "ninguém aceitou no site; tente de novo"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that behaves like the Nexus: gives a token, then the key once accepted.
    #[test]
    fn the_key_comes_after_the_page_opens() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // SAFETY: no other test reads this variable.
        unsafe { std::env::set_var("LINMODS_NEXUS_SSO", format!("ws://{} lin-mods", l.local_addr().unwrap())) };
        let t = std::thread::spawn(move || {
            let mut ws = tungstenite::accept(l.accept().unwrap().0).unwrap();
            let hello: serde_json::Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            ws.send(Message::text(r#"{"success":true,"data":{"connection_token":"t"}}"#)).unwrap();
            ws.send(Message::text(r#"{"success":true,"data":{"api_key":"the-key"}}"#)).unwrap();
            hello
        });
        let mut page = String::new();
        assert_eq!(run(|u| page = u.to_string()).unwrap(), "the-key");
        let id = t.join().unwrap()["id"].as_str().unwrap().to_string();
        assert_eq!((id.len(), page), (36, format!("https://www.nexusmods.com/sso?id={id}&application=lin-mods")));
    }
}
