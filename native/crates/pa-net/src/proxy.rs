//! HTTP-42: the proxy the WebSocket honours. reqwest reads `HTTP(S)_PROXY`/`NO_PROXY` itself for
//! plain requests; the room socket goes through yawc, which has no environment support, so the
//! same variables are read here and the connection is tunnelled (`CONNECT`, or SOCKS5 through
//! yawc's own client).

use std::net::IpAddr;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// A proxy to go through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proxy {
    /// `http://[user:pass@]host:port`: tunnel with `CONNECT`.
    HttpConnect {
        /// Proxy host.
        host: String,
        /// Proxy port.
        port: u16,
        /// `user:password` for `Proxy-Authorization: Basic`.
        credentials: Option<String>,
    },
    /// `socks5://` / `socks5h://`.
    Socks5(url::Url),
}

fn first_env(env: &dyn Fn(&str) -> Option<String>, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|n| env(n).filter(|v| !v.trim().is_empty()))
}

/// Whether `host` is excluded by a `NO_PROXY` list: `*`, an exact host or IP, a domain suffix
/// (with or without a leading dot), or an IPv4 CIDR.
pub fn no_proxy_matches(list: &str, host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    list.split(',')
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .any(|e| {
            if e == "*" {
                return true;
            }
            // `host:port` (one colon) loses its port; an IPv6 literal keeps its colons.
            let e = if e.matches(':').count() == 1 {
                e.split(':').next().unwrap_or(&e).to_owned()
            } else {
                e
            };
            if let (Some((net, bits)), Ok(ip)) = (e.split_once('/'), host.parse::<IpAddr>())
                && let (Ok(net), Ok(bits)) = (net.parse::<IpAddr>(), bits.parse::<u32>())
            {
                return cidr_contains(net, bits, ip);
            }
            let suffix = e.trim_start_matches('.');
            host == suffix || host.ends_with(&format!(".{suffix}"))
        })
}

fn cidr_contains(net: IpAddr, bits: u32, ip: IpAddr) -> bool {
    match (net, ip) {
        (IpAddr::V4(n), IpAddr::V4(i)) if bits <= 32 => {
            let mask = if bits == 0 {
                0
            } else {
                u32::MAX << (32 - bits)
            };
            u32::from(n) & mask == u32::from(i) & mask
        }
        (IpAddr::V6(n), IpAddr::V6(i)) if bits <= 128 => {
            let mask = if bits == 0 {
                0
            } else {
                u128::MAX << (128 - bits)
            };
            u128::from(n) & mask == u128::from(i) & mask
        }
        _ => false,
    }
}

/// The proxy for a connection to `host` over `secure` (wss) or plain (ws), from an environment
/// lookup. `None` means connect directly. A set but unusable proxy value is an `Err` (a silent
/// direct connection would bypass what the user configured).
pub fn from_env(
    env: &dyn Fn(&str) -> Option<String>,
    secure: bool,
    host: &str,
) -> Result<Option<Proxy>, String> {
    if let Some(no) = first_env(env, &["NO_PROXY", "no_proxy"])
        && no_proxy_matches(&no, host)
    {
        return Ok(None);
    }
    let names: &[&str] = if secure {
        &["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
    } else {
        &["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
    };
    let Some(raw) = first_env(env, names) else {
        return Ok(None);
    };
    let raw = raw.trim();
    let with_scheme = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("http://{raw}")
    };
    let url =
        url::Url::parse(&with_scheme).map_err(|e| format!("bad proxy address {raw:?}: {e}"))?;
    match url.scheme() {
        "http" => {
            let host = url
                .host_str()
                .ok_or_else(|| format!("proxy address {raw:?} has no host"))?
                .to_owned();
            let port = url.port_or_known_default().unwrap_or(80);
            let credentials = if url.username().is_empty() {
                None
            } else {
                Some(format!(
                    "{}:{}",
                    url.username(),
                    url.password().unwrap_or("")
                ))
            };
            Ok(Some(Proxy::HttpConnect {
                host: host.trim_matches(['[', ']']).to_owned(),
                port,
                credentials,
            }))
        }
        "socks5" | "socks5h" => Ok(Some(Proxy::Socks5(url))),
        other => Err(format!("unsupported proxy scheme {other}://")),
    }
}

/// The process environment as a lookup.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Opens a TCP connection to `host:port`, directly or through `proxy`.
pub async fn connect(proxy: Option<&Proxy>, target: &url::Url) -> std::io::Result<TcpStream> {
    let host = target
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_owned();
    let port = target.port_or_known_default().unwrap_or(80);
    match proxy {
        None => TcpStream::connect((host.as_str(), port)).await,
        Some(Proxy::HttpConnect {
            host: ph,
            port: pp,
            credentials,
        }) => {
            let mut s = TcpStream::connect((ph.as_str(), *pp)).await?;
            http_connect(&mut s, &host, port, credentials.as_deref()).await?;
            Ok(s)
        }
        Some(Proxy::Socks5(url)) => {
            let p = yawc::Proxy::socks5(url.clone()).map_err(std::io::Error::other)?;
            p.connect(target, None).await.map_err(std::io::Error::other)
        }
    }
}

/// `CONNECT host:port`, reading the answer up to the blank line; anything but 2xx is an error.
async fn http_connect(
    s: &mut TcpStream,
    host: &str,
    port: u16,
    credentials: Option<&str>,
) -> std::io::Result<()> {
    use base64::Engine as _;
    let authority = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut req = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(c) = credentials {
        let b = base64::engine::general_purpose::STANDARD.encode(c);
        req.push_str(&format!("Proxy-Authorization: Basic {b}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).await?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err(std::io::Error::other("proxy answer too long"));
        }
        if s.read(&mut byte).await? == 0 {
            return Err(std::io::Error::other("proxy closed the connection"));
        }
        head.push(byte[0]);
    }
    let line = String::from_utf8_lossy(&head)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned();
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "proxy refused the tunnel: {line}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn http_42_the_variables_pick_the_proxy() {
        let e = env(&[
            ("HTTPS_PROXY", "http://u:p@proxy.local:3128"),
            ("HTTP_PROXY", "proxy2:8080"),
        ]);
        assert_eq!(
            from_env(&e, true, "example.com").unwrap(),
            Some(Proxy::HttpConnect {
                host: "proxy.local".into(),
                port: 3128,
                credentials: Some("u:p".into())
            })
        );
        assert_eq!(
            from_env(&e, false, "example.com").unwrap(),
            Some(Proxy::HttpConnect {
                host: "proxy2".into(),
                port: 8080,
                credentials: None
            })
        );
        assert_eq!(from_env(&env(&[]), true, "x").unwrap(), None);
        assert!(matches!(
            from_env(&env(&[("ALL_PROXY", "socks5://s:1080")]), true, "x").unwrap(),
            Some(Proxy::Socks5(_))
        ));
        assert!(from_env(&env(&[("ALL_PROXY", "ftp://s")]), true, "x").is_err());
    }

    #[test]
    fn http_42_no_proxy() {
        let list = "localhost, .internal.example,10.0.0.0/8,exact.host";
        for h in [
            "localhost",
            "a.internal.example",
            "internal.example",
            "10.2.3.4",
            "exact.host",
        ] {
            assert!(no_proxy_matches(list, h), "{h}");
        }
        for h in [
            "example.com",
            "11.0.0.1",
            "xinternal.example",
            "notlocalhost",
        ] {
            assert!(!no_proxy_matches(list, h), "{h}");
        }
        assert!(no_proxy_matches("*", "anything"));
        let e = env(&[("HTTPS_PROXY", "http://p:1"), ("NO_PROXY", "127.0.0.1")]);
        assert_eq!(from_env(&e, true, "127.0.0.1").unwrap(), None);
    }

    #[tokio::test]
    async fn http_42_connect_tunnel_reaches_the_target() {
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tport = target.local_addr().unwrap().port();
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pport = proxy.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            let (mut c, _) = proxy.accept().await.unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                c.read_exact(&mut b).await.unwrap();
                head.push(b[0]);
            }
            *seen2.lock().unwrap() = String::from_utf8_lossy(&head).into_owned();
            let mut up = TcpStream::connect(("127.0.0.1", tport)).await.unwrap();
            c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .await
                .unwrap();
            let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
        });
        tokio::spawn(async move {
            let (mut t, _) = target.accept().await.unwrap();
            t.write_all(b"hello").await.unwrap();
        });
        let url = url::Url::parse(&format!("ws://127.0.0.1:{tport}/x")).unwrap();
        let p = Proxy::HttpConnect {
            host: "127.0.0.1".into(),
            port: pport,
            credentials: Some("u:p".into()),
        };
        let mut s = connect(Some(&p), &url).await.unwrap();
        let mut got = [0u8; 5];
        s.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        let head = seen.lock().unwrap().clone();
        assert!(
            head.starts_with(&format!("CONNECT 127.0.0.1:{tport} HTTP/1.1\r\n")),
            "{head}"
        );
        assert!(
            head.contains("Proxy-Authorization: Basic dTpw\r\n"),
            "{head}"
        );
        // a refusal is an error
        let refusing = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rport = refusing.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut c, _) = refusing.accept().await.unwrap();
            let mut b = [0u8; 256];
            let _ = c.read(&mut b).await;
            c.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n")
                .await
                .unwrap();
        });
        let p = Proxy::HttpConnect {
            host: "127.0.0.1".into(),
            port: rport,
            credentials: None,
        };
        let err = connect(Some(&p), &url).await.unwrap_err();
        assert!(err.to_string().contains("403"), "{err}");
    }
}
