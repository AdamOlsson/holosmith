//! The pinned-source proxy's pure destination policy and both transports (CONNECT and plain HTTP), driven over
//! local stand-in servers with a fake resolver adapter so no internet is needed.

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use holosmith_proxy::egress::Request;
use holosmith_proxy::pinned::{self, Action, Network, Refusal, Rules};

fn connect_request(target: &str) -> Request {
    Request {
        method: "CONNECT".to_string(),
        target: target.to_string(),
        session: None,
    }
}

fn http_request(method: &str, target: &str) -> Request {
    Request {
        method: method.to_string(),
        target: target.to_string(),
        session: None,
    }
}

#[test]
fn the_exact_allow_list_permits_only_its_hosts_and_ports() {
    let rules = Rules::new(["deb.debian.org", "registry.npmjs.org", "musl.cc"]);
    for host in ["deb.debian.org", "registry.npmjs.org", "musl.cc"] {
        assert!(rules.permits(host), "{host}");
    }
    for host in [
        "sub.debian.org",
        "deb.debian.org.attacker.example",
        "evilregistry.npmjs.org",
        "example.com",
    ] {
        assert!(!rules.permits(host), "{host}");
    }
    assert_eq!(
        rules.decide(&connect_request("musl.cc:443")),
        Ok(Action::Tunnel {
            host: "musl.cc".to_string(),
            port: 443
        })
    );
    assert!(matches!(
        rules.decide(&connect_request("musl.cc:80")),
        Err(Refusal::NotTls { .. })
    ));
    assert!(matches!(
        rules.decide(&connect_request("example.com:443")),
        Err(Refusal::NotListed { .. })
    ));
    assert!(matches!(
        rules.decide(&connect_request("not a target")),
        Err(Refusal::Malformed { .. })
    ));
}

#[test]
fn plain_http_requires_an_allow_listed_absolute_http_target() {
    let rules = Rules::new(["deb.debian.org", "registry.npmjs.org"]);
    assert_eq!(
        rules.decide(&http_request(
            "GET",
            "http://deb.debian.org/debian/dists/bookworm/Release"
        )),
        Ok(Action::Forward {
            host: "deb.debian.org".to_string(),
            port: 80,
            target: "/debian/dists/bookworm/Release".to_string(),
        })
    );
    assert_eq!(
        rules.decide(&http_request("GET", "http://deb.debian.org:80/")),
        Ok(Action::Forward {
            host: "deb.debian.org".to_string(),
            port: 80,
            target: "/".to_string(),
        })
    );
    assert_eq!(
        rules.decide(&http_request("GET", "http://deb.debian.org?mirror=1")),
        Ok(Action::Forward {
            host: "deb.debian.org".to_string(),
            port: 80,
            target: "/?mirror=1".to_string(),
        })
    );
    for target in [
        "http://example.com/",
        "http://deb.debian.org:443/",
        "https://deb.debian.org/",
        "http://user@deb.debian.org/",
        "/debian/Release",
    ] {
        let decided = rules.decide(&http_request("GET", target));
        assert!(
            decided.is_err(),
            "{target} must be refused, got {decided:?}"
        );
    }
    let https = rules
        .decide(&http_request("GET", "https://deb.debian.org/"))
        .expect_err("https absolute-form is refused");
    assert!(matches!(https, Refusal::NotHttp { .. }));
    assert_eq!(https.status(), 403);
    for method in ["POST", "PUT", "PATCH", "DELETE", "HEAD", "TRACE", "OPTIONS"] {
        assert!(
            matches!(
                rules.decide(&http_request(method, "http://deb.debian.org/")),
                Err(Refusal::Malformed { .. })
            ),
            "{method} must be refused"
        );
    }
}

#[test]
fn every_resolved_private_address_is_refused_even_when_the_name_is_listed() {
    let rules = Rules::new(["localhost", "deb.debian.org"]);
    let addresses = [
        "127.0.0.1:80".parse().expect("loopback"),
        "10.0.0.5:80".parse().expect("private"),
    ];
    let refusal = pinned::check_addresses("deb.debian.org", &addresses)
        .expect_err("a listed name resolving inside the machine is still refused");
    assert!(matches!(refusal, Refusal::Inside { .. }));
    assert_eq!(refusal.status(), 403);
    assert!(refusal.sentence().contains("machine"), "{refusal}");
    assert_eq!(
        pinned::check_addresses(
            "deb.debian.org",
            &["151.101.2.132:80".parse().expect("public")]
        ),
        Ok(())
    );
    let _ = rules;
}

#[test]
fn the_default_rules_are_the_fixed_pin_file_and_no_arbitrary_host() {
    let rules = Rules::pinned();
    assert_eq!(
        rules.allow().len(),
        holosmith_core::pins::pinned_hosts().len()
    );
    for host in holosmith_core::pins::pinned_hosts() {
        assert!(rules.permits(host), "the pin lacks {host}");
    }
    assert!(!rules.permits("example.com"));
    assert!(!rules.permits("linear.app"));
}

struct FakeNetwork {
    targets: HashMap<String, SocketAddr>,
}

impl Network for FakeNetwork {
    fn resolve<'a>(
        &'a self,
        host: &'a str,
        _port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, Refusal>> + Send + 'a>> {
        Box::pin(async move {
            self.targets
                .get(host)
                .map(|address| vec![*address])
                .ok_or_else(|| Refusal::Unreachable {
                    host: host.to_string(),
                    detail: "no fixture target".to_string(),
                })
        })
    }

    fn connect<'a>(
        &'a self,
        addresses: &'a [SocketAddr],
    ) -> Pin<Box<dyn Future<Output = Result<TcpStream, String>> + Send + 'a>> {
        Box::pin(async move {
            for address in addresses {
                if let Ok(stream) = TcpStream::connect(address).await {
                    return Ok(stream);
                }
            }
            Err("nothing answered".to_string())
        })
    }
}

#[tokio::test]
async fn an_allow_listed_connect_is_tunnelled_to_the_fake_host_adapter() {
    let upstream = TcpListener::bind("127.0.0.1:0").await.expect("upstream");
    let upstream_addr = upstream.local_addr().expect("addr");
    let echo = tokio::spawn(async move {
        let (mut socket, _) = upstream.accept().await.expect("accept upstream");
        let mut buffer = [0u8; 64];
        let read = socket.read(&mut buffer).await.expect("read");
        socket.write_all(&buffer[..read]).await.expect("write");
    });
    let proxy_listener = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let proxy_addr = proxy_listener.local_addr().expect("addr");
    let mut targets = HashMap::new();
    targets.insert("pinned.example".to_string(), upstream_addr);
    let network = Arc::new(FakeNetwork { targets });
    let rules = Arc::new(Rules::new(["pinned.example"]));
    let server = tokio::spawn(async move {
        let (stream, _) = proxy_listener.accept().await.expect("accept");
        pinned::handle_with(stream, &rules, network.as_ref()).await;
    });

    let mut client = TcpStream::connect(proxy_addr).await.expect("proxy");
    client
        .write_all(b"CONNECT pinned.example:443 HTTP/1.1\r\nHost: pinned.example:443\r\n\r\n")
        .await
        .expect("write");
    let mut head = Vec::new();
    loop {
        let mut byte = [0u8; 1];
        client.read_exact(&mut byte).await.expect("head");
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    assert_eq!(
        String::from_utf8(head).expect("ascii"),
        "HTTP/1.1 200 Connection Established\r\n\r\n"
    );
    client.write_all(b"hello").await.expect("write tunnel");
    let mut echoed = [0u8; 5];
    client.read_exact(&mut echoed).await.expect("echo");
    assert_eq!(&echoed, b"hello");
    drop(client);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), echo).await;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), server).await;
}

#[tokio::test]
async fn an_allow_listed_plain_http_request_reaches_the_fake_http_server() {
    let upstream = TcpListener::bind("127.0.0.1:0").await.expect("upstream");
    let upstream_addr = upstream.local_addr().expect("addr");
    let seen = tokio::spawn(async move {
        let (mut socket, _) = upstream.accept().await.expect("accept upstream");
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];
        loop {
            let read = socket.read(&mut buffer).await.expect("read");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..read]);
            if request.windows(4).any(|window| window == b"\r\n\r\n") {
                break;
            }
        }
        let text = String::from_utf8(request.clone()).expect("request utf8");
        assert!(
            text.starts_with("GET /debian/Release HTTP/1.1\r\n"),
            "{text}"
        );
        assert!(text.contains("Host: pinned.example\r\n"), "{text}");
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .expect("response");
        text
    });
    let proxy_listener = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let proxy_addr = proxy_listener.local_addr().expect("addr");
    let mut targets = HashMap::new();
    targets.insert("pinned.example".to_string(), upstream_addr);
    let network = Arc::new(FakeNetwork { targets });
    let rules = Arc::new(Rules::new(["pinned.example"]));
    let server = tokio::spawn(async move {
        let (stream, _) = proxy_listener.accept().await.expect("accept");
        pinned::handle_with(stream, &rules, network.as_ref()).await;
    });

    let mut client = TcpStream::connect(proxy_addr).await.expect("proxy");
    client
        .write_all(
            b"GET http://pinned.example/debian/Release HTTP/1.1\r\nHost: pinned.example\r\n\
              Proxy-Connection: keep-alive\r\n\r\n",
        )
        .await
        .expect("write");
    let mut answer = Vec::new();
    client.read_to_end(&mut answer).await.expect("answer");
    let answer = String::from_utf8(answer).expect("utf8");
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert!(answer.ends_with("\r\n\r\nok"), "{answer}");
    let text = tokio::time::timeout(std::time::Duration::from_secs(2), seen)
        .await
        .expect("server ended")
        .expect("server");
    assert!(!text.contains("Proxy-Connection"), "{text}");
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), server).await;
}

struct FakeInsideNetwork;

impl Network for FakeInsideNetwork {
    fn resolve<'a>(
        &'a self,
        host: &'a str,
        _port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, Refusal>> + Send + 'a>> {
        Box::pin(async move {
            let addresses = vec!["127.0.0.1:443".parse().expect("loopback")];
            pinned::check_addresses(host, &addresses)?;
            Ok(addresses)
        })
    }

    fn connect<'a>(
        &'a self,
        _addresses: &'a [SocketAddr],
    ) -> Pin<Box<dyn Future<Output = Result<TcpStream, String>> + Send + 'a>> {
        Box::pin(async move { Err("the inside refusal happens before any connect".to_string()) })
    }
}

#[tokio::test]
async fn a_pinned_host_resolving_inside_the_machine_is_refused_on_the_wire() {
    let proxy_listener = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let proxy_addr = proxy_listener.local_addr().expect("addr");
    let network = Arc::new(FakeInsideNetwork);
    let rules = Arc::new(Rules::pinned());
    let server = tokio::spawn(async move {
        let (stream, _) = proxy_listener.accept().await.expect("accept");
        pinned::handle_with(stream, &rules, network.as_ref()).await;
    });
    let mut client = TcpStream::connect(proxy_addr).await.expect("proxy");
    client
        .write_all(b"CONNECT deb.debian.org:443 HTTP/1.1\r\nHost: deb.debian.org\r\n\r\n")
        .await
        .expect("write");
    let mut answer = String::new();
    client.read_to_string(&mut answer).await.expect("read");
    assert!(answer.starts_with("HTTP/1.1 403 Forbidden"), "{answer}");
    assert!(answer.contains("never dials into the machine"), "{answer}");
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), server).await;
}

#[tokio::test]
async fn a_non_listed_destination_is_refused_without_dialling_the_adapter() {
    let proxy_listener = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let proxy_addr = proxy_listener.local_addr().expect("addr");
    let network = Arc::new(FakeNetwork {
        targets: HashMap::new(),
    });
    let rules = Arc::new(Rules::new(["pinned.example"]));
    let server = tokio::spawn(async move {
        let (stream, _) = proxy_listener.accept().await.expect("accept");
        pinned::handle_with(stream, &rules, network.as_ref()).await;
    });
    let mut client = TcpStream::connect(proxy_addr).await.expect("proxy");
    client
        .write_all(b"GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n")
        .await
        .expect("write");
    let mut answer = String::new();
    client.read_to_string(&mut answer).await.expect("read");
    assert!(answer.starts_with("HTTP/1.1 403 Forbidden"), "{answer}");
    assert!(answer.contains("allow-list"), "{answer}");
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), server).await;
}
