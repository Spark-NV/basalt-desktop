//! The end of a sign-in in the browser: the request it comes back with to this computer, and the page it is shown.
use std::time::Duration;

use reqwest::Url;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// The address a browser asks for.
pub async fn asked(mut stream: TcpStream) -> Option<(TcpStream, Url)> {
    let mut head = vec![];
    let read = async {
        let mut part = [0; 2048];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 1 << 15 {
            match stream.read(&mut part).await {
                Ok(n) if n > 0 => head.extend_from_slice(&part[..n]),
                _ => return,
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.ok()?;
    let head = String::from_utf8_lossy(&head);
    let mut lines = head.lines();
    let target = lines.next()?.strip_prefix("GET ")?.split(' ').next()?;
    let host = lines.filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("host"));
    let host = host.map_or("127.0.0.1", |(_, v)| v.trim());
    let url = Url::parse(&format!("http://{host}{target}")).ok()?;
    Some((stream, url))
}

pub async fn page(mut stream: TcpStream, status: &str, title: &str, about: &str) {
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Basalt</title><style>body{{background:#101113;color:#e9eaec;\
         font:16px system-ui;display:grid;place-content:center;height:90vh;text-align:center}}p{{color:#9a9da4}}</style>\
         <h2>{}</h2><p>{}</p>",
        safe(title),
        safe(about)
    );
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\
         cache-control: no-store\r\nreferrer-policy: no-referrer\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all((head + &body).as_bytes()).await;
    let _ = stream.shutdown().await;
}
