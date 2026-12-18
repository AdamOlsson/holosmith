//! Session identifiers, name validation and the machine-owned networks.

use holosmith_core::broker_protocol::{NetworkKind, ProxyKind};
use holosmith_core::container::{container_name, network_name};

use super::Refusal;

/// Whether `name` is one safe single path/name segment.
pub fn safe_name(name: &str, max: usize) -> bool {
    !name.is_empty()
        && name.len() <= max
        && !name.starts_with('-')
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Validate a session id: one safe segment, never `.` or `..`.
pub fn validate_session_id(session_id: &str) -> Result<(), Refusal> {
    if safe_name(session_id, 128) {
        Ok(())
    } else {
        Err(Refusal::new(
            "invalid_session",
            format!(
                "`{session_id}` is not a safe session id: one segment of letters, digits, `.`, `_` and `-`"
            ),
        ))
    }
}

/// Validate a container/network name a request asks to inspect or remove.
pub fn validate_name(name: &str) -> Result<(), Refusal> {
    if safe_name(name, 255) {
        Ok(())
    } else {
        Err(Refusal::new(
            "invalid_name",
            format!("`{name}` is not a safe container or network name"),
        ))
    }
}

/// Validate a list/sweep prefix: non-empty and one safe fragment.
pub fn validate_prefix(prefix: &str) -> Result<(), Refusal> {
    if safe_name(prefix, 128) {
        Ok(())
    } else {
        Err(Refusal::new(
            "invalid_prefix",
            format!("`{prefix}` is not a safe container or network name prefix"),
        ))
    }
}

/// The session's fixed container name: `s_<id>`.
pub fn session_container_name(session_id: &str) -> Result<String, Refusal> {
    validate_session_id(session_id)?;
    Ok(container_name(session_id))
}

/// The session's fixed private network name: `agents_<id>`.
pub fn session_network_name(session_id: &str) -> Result<String, Refusal> {
    validate_session_id(session_id)?;
    Ok(network_name(session_id))
}

/// Resolve a `NetworkKind` to its name and whether it is internal.
pub fn resolve_network(kind: &NetworkKind) -> Result<(String, bool), Refusal> {
    match kind {
        NetworkKind::Session { session_id } => Ok((session_network_name(session_id)?, true)),
    }
}

/// The fixed alias a proxy `kind` joins a session network under.
pub fn proxy_alias(kind: ProxyKind) -> &'static str {
    crate::proxies::proxy_alias(kind)
}

/// The machine's fixed proxy container name for `kind`.
pub fn proxy_name(kind: ProxyKind) -> &'static str {
    crate::proxies::proxy_name(kind)
}
