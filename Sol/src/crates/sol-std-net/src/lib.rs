#![allow(clippy::cargo_common_metadata)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use sol_utils::TableBuilder;
use mlua::prelude::*;

pub(crate) mod body;
pub(crate) mod client;
mod dns;
pub(crate) mod server;
pub(crate) mod shared;
pub(crate) mod url;

use crate::shared::{hyper::HyperExecutor, tcp::Tcp, tcp_listener::TcpListener, udp::Udp};

use self::{
    client::{stream::WsStream, tcp::TcpConfig},
    server::{config::ServeConfig, handle::ServeHandle},
    shared::{request::Request, response::Response, websocket::Websocket},
};

pub use self::client::fetch;

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/**
    Returns a string containing type definitions for the `net` standard library.
*/
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/**
    Creates the `net` standard library module.

    # Errors

    Errors when out of memory.
*/
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    HyperExecutor::attach(&lua);

    let submodule_http = TableBuilder::new(lua.clone())?
        .with_async_function("request", net_http_request)?
        .with_async_function("serve", net_http_serve)?
        .build_readonly()?;

    let submodule_tcp = TableBuilder::new(lua.clone())?
        .with_async_function("connect", net_tcp_connect)?
        .with_async_function("listen", net_tcp_listen)?
        .build_readonly()?;

    let submodule_udp = TableBuilder::new(lua.clone())?
        .with_async_function("bind", net_udp_bind)?
        .build_readonly()?;

    let submodule_ws = TableBuilder::new(lua.clone())?
        .with_async_function("connect", net_ws_connect)?
        .build_readonly()?;

    let submodule_dns = TableBuilder::new(lua.clone())?
        .with_async_function("resolve", net_dns_resolve)?
        .with_async_function("lookup", net_dns_lookup_address)?
        .with_async_function("lookupAddress", net_dns_lookup_address)?
        .with_async_function("hostToIp", net_dns_host_to_ip)?
        .with_async_function("host_to_ip", net_dns_host_to_ip)?
        .build_readonly()?;

    let submodule_url = TableBuilder::new(lua.clone())?
        .with_function("encode", net_url_encode)?
        .with_function("decode", net_url_decode)?
        .with_function("encodeComponent", net_url_encode_component)?
        .with_function("decodeComponent", net_url_decode_component)?
        .build_readonly()?;

    TableBuilder::new(lua)?
        .with_async_function("request", net_http_request)?
        .with_async_function("socket", net_ws_connect)?
        .with_async_function("serve", net_http_serve)?
        .with_function("urlEncode", net_url_encode)?
        .with_function("urlDecode", net_url_decode)?
        .with_function("urlEncodeComponent", net_url_encode_component)?
        .with_function("urlDecodeComponent", net_url_decode_component)?
        .with_async_function("resolve", net_dns_resolve)?
        .with_async_function("hostToIp", net_dns_host_to_ip)?
        .with_async_function("host_to_ip", net_dns_host_to_ip)?
        .with_async_function("lookupAddress", net_dns_lookup_address)?
        .with_async_function("lookup_address", net_dns_lookup_address)?
        .with_value("http", submodule_http)?
        .with_value("tcp", submodule_tcp)?
        .with_value("udp", submodule_udp)?
        .with_value("ws", submodule_ws)?
        .with_value("dns", submodule_dns)?
        .with_value("url", submodule_url)?
        .build_readonly()
}

async fn net_http_request(lua: Lua, req: Request) -> LuaResult<Response> {
    self::client::send(req, lua).await
}

async fn net_http_serve(lua: Lua, (port, config): (u16, ServeConfig)) -> LuaResult<ServeHandle> {
    self::server::serve(lua, port, config).await
}

async fn net_tcp_connect(_: Lua, (host, port, config): (String, u16, TcpConfig)) -> LuaResult<Tcp> {
    self::client::connect_tcp(host, port, config).await
}

async fn net_tcp_listen(_: Lua, (port, address): (u16, Option<String>)) -> LuaResult<TcpListener> {
    let ip = parse_bind_address(address)?;
    TcpListener::bind(SocketAddr::new(ip, port))
        .await
        .into_lua_err()
}

async fn net_udp_bind(_: Lua, (port, address): (u16, Option<String>)) -> LuaResult<Udp> {
    let ip = parse_bind_address(address)?;
    Udp::bind(SocketAddr::new(ip, port)).await.into_lua_err()
}

fn parse_bind_address(address: Option<String>) -> LuaResult<IpAddr> {
    match address {
        Some(address) => address.parse().map_err(|_| {
            LuaError::RuntimeError(format!(
                "invalid listen address \"{address}\" - expected an IP address"
            ))
        }),
        // Bind to the loopback interface by default so a server is never
        // accidentally exposed to the network
        None => Ok(IpAddr::V4(Ipv4Addr::LOCALHOST)),
    }
}

async fn net_ws_connect(_: Lua, url: String) -> LuaResult<Websocket<WsStream>> {
    let url = url.parse().into_lua_err()?;
    self::client::connect_ws(url).await
}

fn net_url_encode(
    lua: &Lua,
    (lua_string, as_binary): (LuaString, Option<bool>),
) -> LuaResult<LuaString> {
    let as_binary = as_binary.unwrap_or_default();
    let bytes = self::url::encode(lua_string, as_binary)?;
    lua.create_string(bytes)
}

fn net_url_decode(
    lua: &Lua,
    (lua_string, as_binary): (LuaString, Option<bool>),
) -> LuaResult<LuaString> {
    let as_binary = as_binary.unwrap_or_default();
    let bytes = self::url::decode(lua_string, as_binary)?;
    lua.create_string(bytes)
}

fn net_url_encode_component(
    lua: &Lua,
    (lua_string, as_binary): (LuaString, Option<bool>),
) -> LuaResult<LuaString> {
    let as_binary = as_binary.unwrap_or_default();
    let bytes = self::url::encode_component(lua_string, as_binary)?;
    lua.create_string(bytes)
}

fn net_url_decode_component(
    lua: &Lua,
    (lua_string, as_binary): (LuaString, Option<bool>),
) -> LuaResult<LuaString> {
    let as_binary = as_binary.unwrap_or_default();
    let bytes = self::url::decode_component(lua_string, as_binary)?;
    lua.create_string(bytes)
}

async fn net_dns_resolve(lua: Lua, (host, port): (String, Option<u16>)) -> LuaResult<LuaTable> {
    let addresses = self::dns::resolve_addrs(host, port).await?;
    let table = lua.create_table()?;

    for address in addresses {
        let entry = lua.create_table()?;
        entry.set("address", address.ip().to_string())?;
        entry.set("family", self::dns::family_name(address.ip()))?;
        entry.set("port", address.port())?;
        table.push(entry)?;
    }

    Ok(table)
}

async fn net_dns_host_to_ip(_: Lua, (host, port): (String, Option<u16>)) -> LuaResult<String> {
    let addresses = self::dns::resolve_addrs(host, port).await?;
    let Some(address) = addresses.first() else {
        return Err(LuaError::RuntimeError(
            "failed to resolve host - no addresses returned".to_string(),
        ));
    };

    Ok(address.ip().to_string())
}

async fn net_dns_lookup_address(
    lua: Lua,
    (host, port): (String, Option<u16>),
) -> LuaResult<LuaTable> {
    let addresses = self::dns::resolve_addrs(host, port).await?;
    let table = lua.create_table()?;

    for address in addresses {
        table.push(address.ip().to_string())?;
    }

    Ok(table)
}
