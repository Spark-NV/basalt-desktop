//! Getting one page.
use std::net::IpAddr;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{ACCEPT, CONTENT_TYPE, LOCATION};
use reqwest::Url;

use super::markdown;

const LIMIT: Duration = Duration::from_secs(30);
const MAX: usize = 5 << 20;
const REDIRECTS: usize = 20;

#[derive(Debug, PartialEq)]
pub struct Page {
    /// Where it was in the end.
    pub url: String,
    pub title: Option<String>,
    pub text: String,
}

/// The address a model wrote, when it is one that can be read.
pub fn address(text: &str) -> Result<Url, String> {
    let mut url = Url::parse(text.trim()).map_err(|_| format!("{text} is not a full web address"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http and https addresses can be read".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("An address with a name or password in it cannot be read".into());
    }
    url.set_fragment(None);
    Ok(url)
}

/// What the user allows for good: the host with its port.
pub fn site(url: &Url) -> String {
    let host = url.host_str().unwrap_or("");
    url.port().map_or_else(|| host.to_owned(), |p| format!("{host}:{p}"))
}

/// Whether an address is on this computer or in the user's own network.
fn is_near(url: &Url) -> bool {
    let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
    let near4 =
        |ip: std::net::Ipv4Addr| ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified();
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => near4(ip),
        Ok(IpAddr::V6(ip)) => {
            let local = ip.is_loopback() || ip.is_unspecified() || matches!(ip.segments()[0] & 0xfe00, 0xfc00 | 0xfe00);
            local || ip.to_ipv4_mapped().is_some_and(near4)
        }
        Err(_) => {
            host == "localhost" || !host.contains('.') || host.ends_with(".local") || host.ends_with(".localhost")
        }
    }
}

pub async fn page(url: Url) -> Result<Page, String> {
    let host = url.host_str().unwrap_or("the site").to_owned();
    tokio::time::timeout(LIMIT, get(url)).await.unwrap_or_else(|_| Err(format!("{host} took too long to answer")))
}

async fn get(mut url: Url) -> Result<Page, String> {
    basalt_common::fetch::install_tls_provider();
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("Mozilla/5.0 (compatible; basalt/", env!("CARGO_PKG_VERSION"), ")"))
        .build()
        .map_err(|e| e.to_string())?;
    let near = is_near(&url);
    for _ in 0..=REDIRECTS {
        let accept = "text/html,application/xhtml+xml,text/markdown,text/plain,application/json;q=0.9,*/*;q=0.5";
        let sent = client.get(url.clone()).header(ACCEPT, accept).send().await;
        let r = sent.map_err(|e| crate::mcp::web::unreachable(&e, &url).to_string())?;
        let to = r.headers().get(LOCATION).filter(|_| r.status().is_redirection()).and_then(|v| v.to_str().ok());
        let Some(to) = to else { return read(r, url).await };
        let next = url.join(to).map_err(|_| format!("{url} leads to an address that is none: {to}"))?;
        let next = address(next.as_str())?;
        // the user allowed a site, and not what it may point at in their own network
        if is_near(&next) && !near {
            return Err(format!("{url} leads to {next}, which is in your own network"));
        }
        url = next;
    }
    Err("The site leads from one address to the next without an end".into())
}

async fn read(r: reqwest::Response, url: Url) -> Result<Page, String> {
    let status = r.status();
    let kind = r.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if !status.is_success() {
        return Err(format!("{url} answered HTTP {status}"));
    }
    let (mut body, mut stream) = (vec![], r.bytes_stream());
    while let Some(part) = stream.next().await {
        let part = part.map_err(|e| crate::mcp::web::unreachable(&e, &url).to_string())?;
        if body.len() + part.len() > MAX {
            return Err(format!("{url} is larger than {} MB", MAX >> 20));
        }
        body.extend_from_slice(&part);
    }
    let mime = kind.split(';').next().unwrap_or("").trim();
    let looks = |t: &str| {
        let start = t.trim_start_matches('\u{feff}').trim_start().get(..14).unwrap_or("").to_ascii_lowercase();
        start.starts_with("<!doctype html") || start.starts_with("<html")
    };
    let words = ["json", "xml", "javascript", "yaml", "toml"].iter().any(|k| mime.contains(k));
    if !(mime.is_empty() || mime.starts_with("text/") || words) || body.contains(&0) && !body.starts_with(&[0xff, 0xfe])
    {
        let mime = if mime.is_empty() { "a file" } else { mime };
        return Err(format!("{url} is {mime}, which cannot be read as text"));
    }
    let text = decoded(&body, &kind);
    let html = mime == "text/html" || mime == "application/xhtml+xml" || (mime.is_empty() && looks(&text));
    let (title, text) = if html { markdown::page(&text, &url) } else { (None, text) };
    Ok(Page { url: url.into(), title, text })
}

/// The text of a body, by the encoding its header or its first lines name.
fn decoded(body: &[u8], kind: &str) -> String {
    let named = |t: &str| {
        let name = t.split_once("charset=")?.1.trim_start_matches(['"', '\'']);
        encoding_rs::Encoding::for_label(name.split(['"', '\'', ';', ' ', '>', '/']).next()?.as_bytes())
    };
    let start = String::from_utf8_lossy(&body[..body.len().min(1024)]).to_ascii_lowercase();
    let encoding = named(kind).or_else(|| named(&start)).unwrap_or(encoding_rs::UTF_8);
    encoding.decode(body).0.into_owned()
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};

    use super::*;

    async fn site_for_test(uri: Uri, headers: HeaderMap) -> Response {
        let to = |place: &str| (StatusCode::FOUND, [("location", place.to_owned())]).into_response();
        let file = |kind: &str, body: Vec<u8>| ([("content-type", kind.to_owned())], body).into_response();
        assert!(headers["user-agent"].to_str().unwrap().contains("basalt"));
        match uri.path() {
            "/" => file("text/html", b"<title>Home</title><h1>Hi</h1><a href=/b>b</a>".to_vec()),
            "/old" => to("/"),
            "/round" => to("/round"),
            "/file" => to("file:///etc/passwd"),
            "/latin" => file("text/plain; charset=iso-8859-1", vec![b'c', 0xe9]),
            "/meta" => file("text/html", b"<meta charset=\"windows-1252\"><p>\x80 5".to_vec()),
            "/data" => file("application/json", b"{\"a\":1}".to_vec()),
            "/image" => file("image/png", vec![1, 2]),
            "/big" => file("text/plain", vec![b'a'; MAX + 1]),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    #[tokio::test]
    async fn pages_and_text_are_read_and_the_rest_says_why_not() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, axum::Router::new().fallback(site_for_test)).await.unwrap() });
        let get = async |path: &str| page(address(&format!("{base}{path}")).unwrap()).await;
        let home = get("/old#x").await.unwrap();
        assert_eq!((home.url, home.title.as_deref()), (format!("{base}/"), Some("Home")));
        assert_eq!(home.text, format!("# Hi\n\n[b]({base}/b)"));
        for (path, text) in [("/latin", "cé"), ("/meta", "€ 5"), ("/data", "{\"a\":1}")] {
            assert_eq!(get(path).await.unwrap().text, text, "{path}");
        }
        for (path, why) in [
            ("/none", "HTTP 404"),
            ("/image", "is image/png"),
            ("/big", "larger than 5 MB"),
            ("/round", "without an end"),
            ("/file", "Only http"),
        ] {
            let e = get(path).await.unwrap_err();
            assert!(e.contains(why), "{path}: {e}");
        }
    }

    #[test]
    fn only_web_addresses_are_read_and_near_ones_are_known() {
        for bad in ["example.com", "file:///etc/passwd", "ftp://a.test", "https://me@a.test", "https://a:b@a.test"] {
            assert!(address(bad).is_err(), "{bad}");
        }
        assert_eq!(address(" https://a.test/x#y ").unwrap().as_str(), "https://a.test/x");
        assert_eq!(site(&address("https://a.test:8443/x").unwrap()), "a.test:8443");
        let near = |u: &str| is_near(&address(u).unwrap());
        for u in [
            "localhost:1",
            "router",
            "192.168.1.1",
            "10.0.0.1",
            "169.254.169.254",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "nas.local",
        ] {
            assert!(near(&format!("http://{u}/")), "{u}");
        }
        assert!(!near("http://example.com/") && !near("http://8.8.8.8/") && !near("http://[2606:4700::1]/"));
    }
}
