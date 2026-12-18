//! The health endpoint: the keys of the story, and the one endpoint no guard applies to (ADR-0007).

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use axum::Json;
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::drain::Control;
use crate::runtime::Runtime;

/// The name the health payload reports.
pub const NAME: &str = "holosmith";

/// How long a client waits for the answer, connect included: this is a loopback request to a program on this
/// machine, so the bound is the difference between "not serving" and "wedged", never a network's latency.
pub const ASK_TIMEOUT: Duration = Duration::from_secs(3);

/// The largest answer a probe reads before it gives up on the request being a health answer.
const MAX_ANSWER: usize = 8 * 1024;

/// Exactly five keys, in this order. `target` and the rest of the build metadata stay on the
/// startup line and in `version --json`: a key nobody reads is a promise about a shape.
///
/// `machine_name` is what this machine calls itself (ADR-0079): the config key verbatim (`local` by default), not a
/// derived name, because only the operator can choose the label a page shows.
///
/// Two keys have left this payload: the Web Push key pair's public half (`application_server_key`), with the
/// notification channel that needed a pair (ADR-0147), and `preview_origin`, with the listener it named (ADR-0151).
/// `role` left with the hub/server/both roles, and **a payload from a release that still carries any of them
/// parses**, because [`Answer`] simply does not name them.
///
/// `draining` is the last: whether this process is refusing new work because it is waiting for its running turns
/// before a restart ([`crate::drain`]). It is read from the process's own [`Control`] at the moment of asking and
/// never stored: the bit is what the restart clears, so a stored copy would be a second truth about a state that has
/// one.
///
/// The last key is also the body's half of the expand/contract rule: [`Answer`] defaults it, so a client reading a
/// payload with no such key reads it as `false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Health {
    pub name: &'static str,
    pub version: String,
    pub uptime_s: u64,
    pub machine_name: String,
    pub draining: bool,
}

impl Health {
    /// What `GET /api/health` reports for this config and this run, with `drain` being this process's own
    /// draining bit.
    ///
    /// The control is a parameter rather than a field of `Config` or `Runtime` because it belongs to neither: it is
    /// [`crate::http::AppState`]'s, one clone of it per request, and passing it here is what keeps the last key the
    /// truth at the instant the request is answered.
    pub fn of(config: &Config, runtime: &Runtime, drain: &Control) -> Self {
        Self {
            name: NAME,
            version: crate::VERSION.to_string(),
            uptime_s: runtime.uptime_s(),
            machine_name: config.machine_name.clone(),
            draining: drain.is_draining(),
        }
    }
}

/// The handler's body: the payload as JSON.
pub fn respond(health: &Health) -> Json<Health> {
    Json(health.clone())
}

/// The facts of the payload a **client** reads back: what the controller healthcheck and `doctor`'s probe ask
/// about.
///
/// `draining` is the payload's half of the expand/contract rule, applied to a body: `#[serde(default)]`, so a
/// client reading a payload from a release with no such key parses it and reads `false`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Answer {
    pub name: String,
    pub version: String,
    pub uptime_s: u64,
    #[serde(default)]
    pub draining: bool,
}

/// One payload's body as an [`Answer`], or the reason it is not one.
///
/// The one place that turns bytes into this shape, so `ask` and any probe read one payload one way.
pub fn parse_answer(body: &str) -> Result<Answer, serde_json::Error> {
    serde_json::from_str::<Answer>(body)
}

/// Ask `listen` for `GET /api/health` and read the answer back, or say why there is none.
///
/// One reader, so "this machine is serving" has one meaning in the binary rather than two hand-written requests
/// that can drift.
///
/// Hand-written for one loopback request, for the same reason the broker client frames its own socket messages.
/// `/api/health` is guard-exempt, so no header but a `Host` is needed, and `Connection: close` is what makes the
/// read end at the body rather than at a timeout.
pub fn ask(listen: SocketAddr) -> Result<Answer, String> {
    if listen.port() == 0 {
        return Err(format!(
            "{listen} asks the kernel for a port, so there is no address to ask for this machine's health"
        ));
    }
    // An unspecified address is not dialable: the machine's own listener is on loopback.
    let host = if listen.ip().is_unspecified() {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        listen.ip()
    };
    let target = SocketAddr::new(host, listen.port());
    let mut stream = TcpStream::connect_timeout(&target, ASK_TIMEOUT)
        .map_err(|error| format!("GET /api/health on {target} could not be asked ({error})"))?;
    let _ = stream.set_read_timeout(Some(ASK_TIMEOUT));
    let _ = stream.set_write_timeout(Some(ASK_TIMEOUT));
    let request = b"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    stream
        .write_all(request)
        .map_err(|error| format!("GET /api/health on {target} could not be sent ({error})"))?;
    let mut answer = Vec::new();
    let mut buffer = [0_u8; 1024];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                answer.extend_from_slice(&buffer[..read]);
                if answer.len() >= MAX_ANSWER {
                    break;
                }
            }
            Err(error) => {
                return Err(format!(
                    "GET /api/health on {target} was not answered ({error})"
                ));
            }
        }
    }
    read_answer(&target, &answer)
}

/// The status line and the body of one answer, as [`ask`] reads them.
fn read_answer(target: &SocketAddr, answer: &[u8]) -> Result<Answer, String> {
    let text = String::from_utf8_lossy(answer);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("GET /api/health on {target} answered no complete header block"))?;
    let status = head.lines().next().unwrap_or_default();
    if !status.contains(" 200") {
        return Err(format!(
            "GET /api/health on {target} answered {status:?} rather than 200"
        ));
    }
    let answer = parse_answer(body).map_err(|error| {
        format!(
            "GET /api/health on {target} answered a body that is not the health payload ({error})"
        )
    })?;
    if answer.name != NAME {
        return Err(format!(
            "GET /api/health on {target} answered as {:?}, not as {NAME:?}: that address is another program's",
            answer.name
        ));
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Overrides;
    use crate::runtime::Backend;

    fn health(drain: &Control) -> Health {
        let dir = std::env::temp_dir().join(format!("holosmith-health-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // The data root is the test's own: `Config::default` names the machine's, and this machine may have
        // deployed, which would make the machine_name key a fact about the host rather than about this test.
        let mut config = Config {
            data_root: dir,
            ..Config::default()
        };
        config.apply_overrides(&Overrides::default());
        Health::of(&config, &Runtime::started(Backend::Stub), drain)
    }

    #[test]
    fn the_payload_is_exactly_five_keys_in_order() {
        assert_eq!(
            serde_json::to_string(&health(&Control::new())).expect("five fields always serialise"),
            format!(
                r#"{{"name":"holosmith","version":"{}","uptime_s":0,"machine_name":"local","draining":false}}"#,
                crate::VERSION
            )
        );
    }

    #[test]
    fn the_last_key_is_the_processes_own_draining_bit() {
        let drain = Control::new();
        assert!(
            serde_json::to_string(&health(&drain))
                .expect("serialisable")
                .ends_with(r#","draining":false}"#),
            "a machine that is not draining says so"
        );
        assert!(drain.begin(), "the first begin starts the drain");
        assert!(
            serde_json::to_string(&health(&drain))
                .expect("serialisable")
                .ends_with(r#","draining":true}"#),
            "the last key is read from the control at the moment of asking"
        );
    }

    #[test]
    fn a_previous_releases_payload_parses_as_not_draining() {
        // The body a release behind answers: no `draining` and keys this build dropped (`role`, `preview_origin`,
        // `application_server_key`). It must still parse, and "not draining" is the only reading of a machine that
        // cannot say (expand/contract, applied to a body).
        let previous = format!(
            r#"{{"name":"holosmith","version":"{}","role":"server","uptime_s":12,"preview_origin":"http://localhost:8081","application_server_key":null,"machine_name":"local"}}"#,
            crate::VERSION
        );
        let answer =
            parse_answer(&previous).expect("a payload from the release before still parses");
        assert!(!answer.draining, "a payload with no such key is {previous}");
    }

    #[test]
    fn uptime_never_goes_backwards() {
        let runtime = Runtime::started(Backend::Docker);
        let first = runtime.uptime_s();
        let second = runtime.uptime_s();
        assert!(second >= first, "{second} < {first}");
    }

    /// A local health server answering one raw HTTP response and closing.
    fn answer_once(response: String) -> SocketAddr {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let address = listener.local_addr().expect("the bound address");
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0_u8; 512];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(response.as_bytes());
            }
        });
        address
    }

    #[test]
    fn ask_accepts_only_a_holosmith_health_payload() {
        let body = format!(
            r#"{{"name":"holosmith","version":"{}","uptime_s":1,"machine_name":"local","draining":false}}"#,
            crate::VERSION
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let answer = ask(answer_once(response)).expect("a Holosmith payload passes");
        assert_eq!(answer.name, NAME);

        let impostor = r#"{"name":"other","version":"1","uptime_s":1,"draining":false}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{impostor}",
            impostor.len()
        );
        let error = ask(answer_once(response)).expect_err("an impostor name fails");
        assert!(error.contains("other"), "{error}");
        assert!(error.contains(NAME), "{error}");
    }

    #[test]
    fn ask_refuses_a_body_that_is_not_the_health_payload() {
        let response = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
        let error = ask(answer_once(response.to_string())).expect_err("{} is not a payload");
        assert!(error.contains("not the health payload"), "{error}");
    }
}
