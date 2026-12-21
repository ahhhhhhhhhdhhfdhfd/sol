use http_body_util::Full;
use hyper::{
    Method, Request as HyperRequest, StatusCode,
    client::conn::http1::handshake,
    header::{ACCEPT, CONTENT_LENGTH, HOST, HeaderValue, USER_AGENT},
};

use mlua::prelude::*;
use url::Url;

use crate::{
    client::{
        pool::{self, HttpPool, PooledSender},
        stream::HttpStream,
    },
    shared::{
        headers::create_user_agent_header,
        hyper::{HyperExecutor, HyperIo},
        request::Request,
        response::Response,
    },
};

/**
    Sends the request and returns the final response.

    This will follow any redirects returned by the server,
    modifying the request method and body as necessary.

    If the request has a timeout configured, the entire operation
    (connecting, sending, and reading the response body) is raced
    against it and errors once the deadline has passed.
*/
pub async fn send(request: Request, lua: Lua) -> LuaResult<Response> {
    let Some(timeout) = request.timeout else {
        return send_inner(request, lua).await;
    };

    let timer = async_io::Timer::after(timeout);
    let result = futures_lite::future::or(async { Some(send_inner(request, lua).await) }, async {
        timer.await;
        None
    })
    .await;

    match result {
        Some(result) => result,
        None => Err(LuaError::RuntimeError(format!(
            "request timed out after {} seconds",
            timeout.as_secs_f64()
        ))),
    }
}

/// Attaches the connection pool to the Lua state, if it is not there yet.
fn attach_pool(lua: &Lua) {
    if lua.app_data_ref::<HttpPool>().is_none() {
        lua.set_app_data(HttpPool::default());
    }
}

fn checkout(lua: &Lua, origin: &str) -> Option<PooledSender> {
    let pool = lua.app_data_ref::<HttpPool>()?;
    pool.checkout(origin)
}

fn checkin(lua: &Lua, origin: String, sender: PooledSender) {
    if let Some(pool) = lua.app_data_ref::<HttpPool>() {
        pool.checkin(origin, sender);
    }
}

async fn connect(lua: &Lua, url: &Url) -> LuaResult<PooledSender> {
    let stream = HttpStream::connect_url(url.clone()).await?;
    let (sender, conn) = handshake(HyperIo::from(stream)).await.into_lua_err()?;
    HyperExecutor::execute(lua.clone(), conn);
    Ok(sender)
}

async fn send_inner(mut request: Request, lua: Lua) -> LuaResult<Response> {
    let mut url = request
        .inner
        .uri()
        .to_string()
        .parse::<Url>()
        .into_lua_err()?;

    // Some headers are required by most if not
    // all servers, make sure those are present...
    if !request.headers().contains_key(USER_AGENT.as_str()) {
        let ua = create_user_agent_header(&lua)?;
        let ua = HeaderValue::from_str(&ua).unwrap();
        request.inner.headers_mut().insert(USER_AGENT, ua);
    }
    if !request.headers().contains_key(CONTENT_LENGTH.as_str()) && request.method() != Method::GET {
        let len = request.body().len().to_string();
        let len = HeaderValue::from_str(&len).unwrap();
        request.inner.headers_mut().insert(CONTENT_LENGTH, len);
    }
    if !request.headers().contains_key(ACCEPT.as_str()) {
        let accept = HeaderValue::from_static("*/*");
        request.inner.headers_mut().insert(ACCEPT, accept);
    }

    attach_pool(&lua);

    // A request that failed on an idle connection is retried once on a
    // fresh one, but only when replaying it is safe.
    let mut retried = false;
    let mut force_fresh = false;

    // ... we can now safely continue and send the request
    loop {
        let origin = pool::origin_key(&url);

        let pooled = if force_fresh {
            None
        } else {
            origin.as_deref().and_then(|key| checkout(&lua, key))
        };
        let mut sender = match pooled {
            Some(sender) => sender,
            None => {
                force_fresh = false;
                connect(&lua, &url).await?
            }
        };

        // A pooled connection may have been closed by the peer while it was
        // idle; `ready` reports that instead of writing into a dead socket.
        if let Err(err) = sender.ready().await {
            if !retried && (err.is_canceled() || request.method().is_idempotent()) {
                retried = true;
                force_fresh = true;
                continue;
            }
            return Err(err.into_lua_err());
        }

        let (mut parts, body) = request.clone_inner().into_parts();
        let request_close = pool::wants_close(&parts.headers);
        if let Some(host) = parts.uri.host() {
            let host = HeaderValue::from_str(host).unwrap();
            parts.headers.insert(HOST, host);
        }

        let data = HyperRequest::from_parts(parts, Full::new(body.into_bytes()));
        let incoming = match sender.send_request(data).await {
            Ok(incoming) => incoming,
            Err(err) => {
                if !retried && (err.is_canceled() || request.method().is_idempotent()) {
                    retried = true;
                    force_fresh = true;
                    continue;
                }
                return Err(err.into_lua_err());
            }
        };

        if super::try_follow_redirect(&mut url, &mut request, &incoming)
            .map_err(LuaError::external)?
        {
            // The redirect body was not consumed, so this connection
            // cannot be reused for another request.
            continue;
        }

        let server_close = pool::wants_close(incoming.headers());
        let upgraded = incoming.status() == StatusCode::SWITCHING_PROTOCOLS;
        let response = Response::from_incoming(incoming, request.decompress).await;

        // The body has been read to the end, so the connection is idle and
        // safe to hand to a later request - unless either side asked for it
        // to be closed, or it was upgraded to another protocol.
        if response.is_ok() && !request_close && !server_close && !upgraded {
            if let Some(origin) = origin {
                checkin(&lua, origin, sender);
            }
        }

        break response;
    }
}
