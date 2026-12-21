use std::{
    io::Error as IoError,
    net::{IpAddr, SocketAddr},
};

use mlua::prelude::*;

/**
    Resolves a host name into socket addresses.

    Resolution is performed through [`async_net::resolve`], which runs the
    blocking `ToSocketAddrs` lookup on a blocking thread pool - no async DNS
    crate is needed for this.

    When `port` is given it is used for every returned address. When it is
    omitted, the host is first treated as a `"host:port"` pair (so
    `"example.com:443"` works), falling back to port `0`.

    Duplicate addresses are removed while preserving resolver order, and an
    empty result is treated as a failure.
*/
pub(crate) async fn resolve_addrs(host: String, port: Option<u16>) -> LuaResult<Vec<SocketAddr>> {
    if host.is_empty() {
        return Err(LuaError::RuntimeError(
            "failed to resolve host \"\" - host is empty".to_string(),
        ));
    }

    let display_host = host.clone();

    let result = match port {
        Some(port) => async_net::resolve((host, port)).await,
        None => match async_net::resolve(host.clone()).await {
            Ok(addresses) => Ok(addresses),
            Err(_) => async_net::resolve((host, 0)).await,
        },
    };

    let addresses = result.map_err(|err| resolve_error(&display_host, &err))?;
    let addresses = dedupe(addresses);

    if addresses.is_empty() {
        return Err(LuaError::RuntimeError(format!(
            "failed to resolve host \"{display_host}\" - no addresses returned"
        )));
    }

    Ok(addresses)
}

/**
    Builds the error used for a failed host lookup.

    The wording is intentional and stable: `failed to resolve host "<host>" - <cause>`.
*/
fn resolve_error(host: &str, err: &IoError) -> LuaError {
    LuaError::RuntimeError(format!("failed to resolve host \"{host}\" - {err}"))
}

/**
    Removes duplicate addresses while keeping the resolver's original order.
*/
fn dedupe(addresses: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let mut unique = Vec::with_capacity(addresses.len());
    for address in addresses {
        if !unique.contains(&address) {
            unique.push(address);
        }
    }
    unique
}

/**
    Returns the human-readable IP family name used in DNS results.
*/
pub(crate) fn family_name(ip: IpAddr) -> &'static str {
    match ip {
        IpAddr::V4(_) => "IPv4",
        IpAddr::V6(_) => "IPv6",
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4};

    use super::*;

    #[test]
    fn family_name_distinguishes_v4_and_v6() {
        assert_eq!(family_name(IpAddr::V4(Ipv4Addr::LOCALHOST)), "IPv4");
        assert_eq!(family_name(IpAddr::V6(Ipv6Addr::LOCALHOST)), "IPv6");
    }

    #[test]
    fn dedupe_keeps_first_occurrence_order() {
        let a = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 80));
        let b = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 443));
        assert_eq!(dedupe(vec![a, b, a, b]), vec![a, b]);
    }

    #[test]
    fn error_wording_names_host_and_cause() {
        let err = resolve_error("no.such.host.invalid", &IoError::other("lookup failed"));
        let message = err.to_string();
        assert!(message.contains("failed to resolve host \"no.such.host.invalid\""));
        assert!(message.contains("lookup failed"));
    }
}
