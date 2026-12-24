//! Reads pages from the public internet, as text a model can use.

use crate::{Cancel, Error, ErrorKind, Secret};
use serde_json::{Value, json};
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{OnceLock, mpsc};
use std::time::Duration;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

const MAX_BYTES: u64 = 5 << 20;

/// Addresses inside a home, office or cloud machine. A page must never be able to point there.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [x, y, ..] = a.octets();
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_multicast()
                || a.is_broadcast()
                || a.is_documentation()
                || x == 0
                || x >= 240
                || x == 100 && (64..128).contains(&y)
                || x == 198 && (y == 18 || y == 19)
                || a == Ipv4Addr::new(192, 0, 0, 192))
        }
        IpAddr::V6(a) => {
            let inner = a.to_ipv4_mapped().or_else(|| match a.segments() {
                // Addresses that carry an IPv4 address inside: NAT64 and 6to4.
                [0x64, 0xff9b, .., h, l] => Some(Ipv4Addr::from((h as u32) << 16 | l as u32)),
                [0x2002, h, l, ..] => Some(Ipv4Addr::from((h as u32) << 16 | l as u32)),
                _ => None,
            });
            match inner {
                Some(v4) => is_public(IpAddr::V4(v4)),
                None => {
                    let first = a.segments()[0];
                    a != Ipv6Addr::LOCALHOST && !a.is_multicast() && (0x2000..0x4000).contains(&first)
                }
            }
        }
    }
}

/// Looks names up and drops every address that is not public, at the moment of connecting.
#[derive(Debug, Default)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.0.resolve(uri, config, timeout)?;
        let mut good = self.empty();
        all.iter().filter(|a| is_public(a.ip())).for_each(|a| good.push(*a));
        if good.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(good) }
    }
}

/// `local` allows addresses that are not public.
pub(crate) fn agent(local: bool) -> ureq::Agent {
    static PUBLIC: OnceLock<ureq::Agent> = OnceLock::new();
    let config = || {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .proxy(None)
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(concat!("touchdown/", env!("CARGO_PKG_VERSION")))
            .build()
    };
    if local {
        return config().into();
    }
    PUBLIC
        .get_or_init(|| ureq::Agent::with_parts(config(), DefaultConnector::default(), PublicOnly::default()))
        .clone()
}

/// Runs a request on its own thread, so stopping does not wait for a slow server.
fn wait<T: Send + 'static>(
    cancel: &Cancel,
    job: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(job()));
    loop {
        cancel.check()?;
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(r) => return r,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err(Error::new(ErrorKind::Network, "the request broke off")),
        }
    }
}

pub enum Page {
    Text {
        url: String,
        title: String,
        text: String,
    },
    /// The page moved to another site, which the caller must approve first.
    Moved(String),
}

/// `https://Docs.Example.com:443/a?b` → `docs.example.com`. `None` for anything but a plain web address.
pub fn host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let place = &rest[..end];
    // A name before `@` makes an address look like another one.
    if place.is_empty() || place.contains(['@', '\\', ' ']) {
        return None;
    }
    let uri: ureq::http::Uri = url[..url.find('#').unwrap_or(url.len())].parse().ok()?;
    uri.host().map(|h| h.trim_end_matches('.').to_lowercase())
}

/// An address on this computer itself.
pub fn this_computer(url: &str) -> bool {
    host(url).is_some_and(|h| matches!(h.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "::1"))
}

fn join(base: &str, to: &str) -> String {
    if to.contains("://") {
        return to.into();
    }
    let scheme = base.split("://").next().unwrap_or("https");
    if let Some(rest) = to.strip_prefix("//") {
        return format!("{scheme}://{rest}");
    }
    let after = scheme.len() + 3;
    let root = base[after..].find('/').map_or(base.len(), |i| i + after);
    if to.starts_with('/') {
        return format!("{}{to}", &base[..root]);
    }
    let path = &base[..base.find(['?', '#']).unwrap_or(base.len())];
    match path[after..].rfind('/') {
        Some(i) => format!("{}/{to}", &path[..i + after]),
        None => format!("{path}/{to}"),
    }
}

/// Reads one page. `local` allows addresses on this computer and is only for tests.
pub fn read(url: &str, local: bool, cancel: &Cancel) -> Result<Page, Error> {
    let bad = |m: &str| Error::new(ErrorKind::Invalid, m);
    let home = host(url).ok_or_else(|| bad("this is not a web address"))?;
    let mut at = url[..url.find('#').unwrap_or(url.len())].to_string();
    // Pages found on the web are read over a safe connection only.
    if !local && at.starts_with("http://") {
        at = at.replacen("http://", "https://", 1);
    }
    for _ in 0..6 {
        let here = at.clone();
        let (status, to, kind, bytes) = wait(cancel, move || {
            let r = agent(local)
                .get(&here)
                .header("accept", "text/markdown, text/plain;q=0.9, text/html;q=0.8, */*;q=0.1")
                .call()
                .map_err(|e| match e {
                    ureq::Error::HostNotFound => {
                        Error::new(ErrorKind::Refused, "there is no public website at this address")
                    }
                    e => Error::new(ErrorKind::Network, format!("the page could not be read: {e}")),
                })?;
            let head = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let (status, to, kind) = (r.status().as_u16(), head("location"), head("content-type"));
            let mut b = vec![];
            r.into_body()
                .into_reader()
                .take(MAX_BYTES)
                .read_to_end(&mut b)
                .map_err(|e| Error::new(ErrorKind::Network, format!("the page broke off: {e}")))?;
            Ok((status, to, kind.to_lowercase(), b))
        })?;
        if (300..400).contains(&status) && !to.is_empty() {
            let next = join(&at, &to);
            let there =
                host(&next).ok_or_else(|| bad("the page points to something that is not a web address"))?;
            let same = |h: &str| h.strip_prefix("www.").unwrap_or(h).to_string();
            if same(&there) != same(&home) {
                return Ok(Page::Moved(next));
            }
            at = if local { next } else { next.replacen("http://", "https://", 1) };
            continue;
        }
        if status >= 400 {
            return Err(Error::new(ErrorKind::Invalid, format!("the site answered with status {status}")));
        }
        let text = String::from_utf8_lossy(&bytes);
        let html = kind.contains("html") || kind.is_empty() && text.trim_start().starts_with('<');
        if !html && !["text/", "json", "xml", "javascript", "yaml"].iter().any(|k| kind.contains(k)) {
            return Err(bad(&format!("this is not a page but a file of type `{kind}`")));
        }
        let (title, text) = if html { page_text(&text, &at) } else { (String::new(), text.into_owned()) };
        return Ok(Page::Text { url: at, title, text });
    }
    Err(bad("the page keeps pointing somewhere else"))
}

fn entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out += &rest[..i];
        rest = &rest[i..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let known = end.and_then(|e| {
            let name = &rest[1..e];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                "ndash" => '–',
                "mdash" => '—',
                "hellip" => '…',
                "copy" => '©',
                "rsquo" => '’',
                "lsquo" => '‘',
                "ldquo" => '“',
                "rdquo" => '”',
                "rarr" => '→',
                "larr" => '←',
                "bull" => '•',
                "middot" => '·',
                "times" => '×',
                _ => {
                    let n = name.strip_prefix('#')?;
                    let code = match n.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, e + 1))
        });
        match known {
            Some((c, n)) => {
                out.push(c);
                rest = &rest[n..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// The value of an attribute inside a tag.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let mut from = 0;
    loop {
        let i = low[from..].find(name)? + from;
        from = i + name.len();
        let rest = tag[from..].trim_start();
        let starts = low[..i].ends_with(char::is_whitespace);
        let Some(v) = rest.strip_prefix('=').filter(|_| starts) else { continue };
        let v = v.trim_start();
        let v = match v.chars().next()? {
            q @ ('"' | '\'') => v[1..].split(q).next()?,
            _ => v.split(|c: char| c.is_whitespace() || c == '>').next()?,
        };
        return Some(entities(v));
    }
}

/// Turns a page into plain text with light Markdown. Returns its title and text.
pub fn page_text(html: &str, base: &str) -> (String, String) {
    let low = html.to_ascii_lowercase();
    let title = low
        .find("<title")
        .and_then(|i| Some(i + low[i..].find('>')? + 1))
        .and_then(|a| Some(entities(&html[a..a + low[a..].find("</title")?])))
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    // The main part, when the page says which it is.
    let part = ["main", "article"].iter().find_map(|t| {
        let a = low
            .find(&format!("<{t}"))
            .filter(|a| low[a + t.len() + 1..].starts_with(|c: char| c == '>' || c.is_whitespace()))?;
        let b = low.rfind(&format!("</{t}"))?;
        (b > a + 200).then_some((a, b))
    });
    let (from, to) = part.unwrap_or((0, html.len()));
    let (html, low) = (&html[from..to], &low[from..to]);
    let mut out = String::new();
    let mut link: Option<(String, usize)> = None;
    let mut pre = 0usize;
    let mut i = 0;
    let line = |out: &mut String, n: usize| {
        while out.ends_with(' ') {
            out.pop();
        }
        let have = out.len() - out.trim_end_matches('\n').len();
        if !out.is_empty() {
            (have..n).for_each(|_| out.push('\n'));
        }
    };
    while i < html.len() {
        if !html[i..].starts_with('<') {
            let end = html[i..].find('<').map_or(html.len(), |e| i + e);
            let text = entities(&html[i..end]);
            if pre > 0 {
                out += &text;
            } else {
                for (n, w) in text.split(char::is_whitespace).enumerate() {
                    if n > 0 && !out.is_empty() && !out.ends_with([' ', '\n']) {
                        out.push(' ');
                    }
                    out += w;
                }
            }
            i = end;
            continue;
        }
        if low[i..].starts_with("<!--") {
            i = low[i..].find("-->").map_or(html.len(), |e| i + e + 3);
            continue;
        }
        let Some(end) = html[i..].find('>').map(|e| i + e) else { break };
        let tag = &html[i + 1..end];
        let closing = tag.starts_with('/');
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        i = end + 1;
        let skipped =
            ["script", "style", "noscript", "svg", "nav", "footer", "template", "iframe", "form", "head"];
        if !closing && !tag.ends_with('/') && skipped.contains(&name.as_str()) {
            i = low[i..].find(&format!("</{name}")).map_or(i, |e| i + e);
            continue;
        }
        match name.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                line(&mut out, 2);
                if !closing {
                    out += &"#".repeat((name.as_bytes()[1] - b'0') as usize);
                    out.push(' ');
                }
            }
            "p" | "table" | "ul" | "ol" | "blockquote" | "section" | "article" => line(&mut out, 2),
            "div" | "tr" | "br" | "dt" | "dd" | "header" | "figure" => line(&mut out, 1),
            "li" if !closing => {
                line(&mut out, 1);
                out += "- ";
            }
            "td" | "th" if closing => out += " | ",
            "pre" => {
                line(&mut out, 1);
                out += "```\n";
                pre = if closing { pre.saturating_sub(1) } else { pre + 1 };
            }
            "code" if pre == 0 => out.push('`'),
            "a" if !closing => {
                link = attribute(tag, "href")
                    .filter(|h| !h.starts_with('#') && !h.contains(':') || h.starts_with("http"))
                    .map(|h| (join(base, &h), out.len()));
            }
            "a" => {
                if let Some((to, at)) = link.take()
                    && out.get(at..).is_some_and(|t| t.trim().chars().count() > 1)
                {
                    out += &format!(" ({to})");
                }
            }
            _ => {}
        }
    }
    let mut text = String::new();
    let mut empty = 0;
    for l in out.lines().map(str::trim_end) {
        empty = if l.is_empty() { empty + 1 } else { 0 };
        if empty < 2 {
            text += l;
            text.push('\n');
        }
    }
    (title, text.trim().to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub text: String,
}

/// Search services: name, address, page that gives out keys.
pub const SEARCH: &[(&str, &str, &str)] = &[
    ("brave", "https://api.search.brave.com/res/v1/web/search", "https://api-dashboard.search.brave.com"),
    ("tavily", "https://api.tavily.com/search", "https://app.tavily.com"),
    ("exa", "https://api.exa.ai/search", "https://dashboard.exa.ai/api-keys"),
    ("searxng", "", ""),
];

/// Searches the web. `url` replaces the usual address, for your own SearXNG server.
pub fn search(
    service: &str,
    url: Option<&str>,
    key: Option<&Secret>,
    query: &str,
    cancel: &Cancel,
) -> Result<Vec<Hit>, Error> {
    let known = SEARCH.iter().find(|s| s.0 == service).ok_or_else(|| {
        Error::new(ErrorKind::Invalid, format!("`{service}` is not a search service Touchdown knows"))
    })?;
    let base = url.filter(|u| !u.is_empty()).unwrap_or(known.1).trim_end_matches('/').to_string();
    if base.is_empty() {
        return Err(Error::new(ErrorKind::Invalid, "searxng needs its address in `search.url`"));
    }
    let key = key.map(|k| k.expose().to_string()).unwrap_or_default();
    let q = escape(query);
    let service = service.to_string();
    let query = query.to_string();
    let (status, body) = wait(cancel, move || {
        let a = crate::http::agent();
        let sent = match service.as_str() {
            "brave" => a
                .get(format!("{base}?q={q}&count=8"))
                .header("accept", "application/json")
                .header("x-subscription-token", &key)
                .call(),
            "searxng" => a.get(format!("{base}/search?q={q}&format=json")).call(),
            "tavily" => a
                .post(&base)
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {key}"))
                .send(json!({"query": query, "max_results": 8}).to_string().as_bytes()),
            _ => a.post(&base).header("content-type", "application/json").header("x-api-key", &key).send(
                json!({"query": query, "numResults": 8, "contents": {"text": {"maxCharacters": 400}}})
                    .to_string()
                    .as_bytes(),
            ),
        };
        let r = sent.map_err(|e| Error::new(ErrorKind::Network, format!("the search failed: {e}")))?;
        let status = r.status().as_u16();
        let mut s = String::new();
        let _ = r.into_body().into_reader().take(MAX_BYTES).read_to_string(&mut s);
        Ok((status, s))
    })?;
    match status {
        200..300 => {}
        401 | 403 => return Err(Error::new(ErrorKind::Auth, "the search service did not accept the key")),
        s => return Err(Error::new(ErrorKind::Busy, format!("the search service answered with status {s}"))),
    }
    let v: Value = serde_json::from_str(&body)
        .map_err(|_| Error::new(ErrorKind::Network, "the search service sent an unreadable answer"))?;
    let list = v["web"]["results"].as_array().or(v["results"].as_array());
    let clean = |v: &Value| page_text(v.as_str().unwrap_or(""), "").1.replace('\n', " ");
    Ok(list
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let text = ["description", "content", "text"].iter().find_map(|k| r[*k].as_str().map(|_| &r[*k]));
            let text = text.map(clean).unwrap_or_default();
            Some(Hit {
                url: r["url"].as_str().filter(|u| host(u).is_some())?.into(),
                title: clean(&r["title"]),
                text: text.chars().take(400).collect(),
            })
        })
        .take(8)
        .collect())
}

/// Percent-encodes everything that is not plainly safe.
pub fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses() {
        for bad in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "2002:7f00:1::",
        ] {
            assert!(!is_public(bad.parse().unwrap()), "{bad}");
        }
        for good in ["1.1.1.1", "140.82.112.3", "2606:4700::1111"] {
            assert!(is_public(good.parse().unwrap()), "{good}");
        }
        assert!(
            matches!(read("http://localhost:1/x", false, &Cancel::default()), Err(e) if e.kind == ErrorKind::Refused)
        );
        assert_eq!(host("https://Docs.Example.com:443/a?b#c").as_deref(), Some("docs.example.com"));
        for bad in ["ftp://a.b", "https://good.com@evil.com/", "file:///etc/passwd", "https://", "x"] {
            assert_eq!(host(bad), None, "{bad}");
        }
    }

    #[test]
    fn pages_become_text() {
        let html = "<html><head><title>A &amp; B</title><style>x{}</style></head><body><nav>menu</nav>
            <h2>How  to</h2><p>Use <code>run()</code> &#8212; see <a href='/docs/x'>the docs</a>.</p>
            <ul><li>one<li>two</ul><pre>a\n  b &lt; c</pre><script>alert('no')</script><!-- no --></body>";
        let (title, text) = page_text(html, "https://e.com/a/b?c");
        assert_eq!(title, "A & B");
        assert_eq!(
            text,
            "## How to\n\nUse `run()` — see the docs (https://e.com/docs/x).\n\n- one\n- two\n\n```\na\n  b < c\n```"
        );
        // Broken pages must not crash.
        for bad in ["<", "<a href=", "&", "&#99999999;", "<p", "é<b>é</b", "<script>", "<pre>&amp"] {
            page_text(bad, "https://e.com");
        }
        assert_eq!(join("https://e.com", "x"), "https://e.com/x");
        assert_eq!(join("https://e.com/a/b?q=/z", "x"), "https://e.com/a/x");
        assert_eq!(join("https://e.com/a", "//f.com/y"), "https://f.com/y");
        assert_eq!(escape("a b&é"), "a%20b%26%C3%A9");
    }
}
