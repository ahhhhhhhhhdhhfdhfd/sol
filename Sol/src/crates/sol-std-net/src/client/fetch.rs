use std::{collections::HashMap, str::FromStr, sync::OnceLock};

use async_executor::Executor;
use http_body_util::Full;
use hyper::{
    Method, Request as HyperRequest, StatusCode,
    body::Bytes,
    client::conn::http1::handshake,
    header::{ACCEPT, CONTENT_LENGTH, HOST, HeaderName, HeaderValue, USER_AGENT},
};

use url::Url;

use crate::{
    client::{
        pool::{self, HttpPool, PooledSender},
        stream::HttpStream,
    },
    shared::{hyper::HyperIo, request::Request, response::Response},
};

// The fetch API has no Lua handle to hang a pool off of, and its connection
// tasks must outlive a single call, so it keeps one process-wide executor
// and one pool.
static EXECUTOR: OnceLock<Executor<'static>> = OnceLock::new();
static POOL: OnceLock<HttpPool> = OnceLock::new();

/**
    Sends a simple request and returns the final response.

    This will follow any redirects returned by the server,
    modifying the request method and body as necessary.

    # WARNING

    This is an API meant only for private consumption by the main `sol`
    crate - unlike other functions in *this* crate, it is NOT guaranteed
    to follow semver or be otherwise stable outside of the private usage.
*/
#[doc(hidden)]
#[allow(clippy::implicit_hasher)]
pub async fn fetch(
    url: Url,
    method: Option<Method>,
    headers: Option<HashMap<String, String>>,
    body: Option<Vec<u8>>,
) -> Result<Response, String> {
    let body = match body {
        Some(body) => Bytes::from(body),
        None => Bytes::new(),
    };

    let mut request = HyperRequest::new(body);
    *request.uri_mut() = url.to_string().parse().unwrap();
    if let Some(method) = method {
        *request.method_mut() = method;
    }
    if let Some(headers) = headers {
        for (key, val) in headers {
            let key = HeaderName::from_str(key.as_str()).map_err(|e| e.to_string())?;
            let val = HeaderValue::from_str(val.as_str()).map_err(|e| e.to_string())?;
            request.headers_mut().insert(key, val);
        }
    }

    // Some headers are required by most if not
    // all servers, make sure those are present...
    if !request.headers().contains_key(USER_AGENT.as_str()) {
        let ua = concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"));
        let ua = HeaderValue::from_str(ua).unwrap();
        request.headers_mut().insert(USER_AGENT, ua);
    }
    if !request.headers().contains_key(CONTENT_LENGTH.as_str()) && request.method() != Method::GET {
        let len = request.body().len().to_string();
        let len = HeaderValue::from_str(&len).unwrap();
        request.headers_mut().insert(CONTENT_LENGTH, len);
    }
    if !request.headers().contains_key(ACCEPT.as_str()) {
        let accept = HeaderValue::from_static("*/*");
        request.headers_mut().insert(ACCEPT, accept);
    }

    // ... we can now safely continue and send the request
    let mut req = Request::from(request);
    req.decompress = true;

    let exec = EXECUTOR.get_or_init(Executor::new);
    let pool = POOL.get_or_init(HttpPool::default);
    let fut = fetch_inner(exec, pool, url, req);
    exec.run(fut).await
}

async fn fetch_inner(
    exec: &Executor<'_>,
    pool: &HttpPool,
    mut url: Url,
    mut request: Request,
) -> Result<Response, String> {
    // A request that failed on an idle connection is retried once on a
    // fresh one, but only when replaying it is safe.
    let mut retried = false;
    let mut force_fresh = false;

    loop {
        let origin = pool::origin_key(&url);

        let pooled = if force_fresh {
            None
        } else {
            origin.as_deref().and_then(|key| pool.checkout(key))
        };
        let mut sender: PooledSender = match pooled {
            Some(sender) => sender,
            None => {
                force_fresh = false;
                let stream = HttpStream::connect_url(url.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                let (sender, conn) = handshake(HyperIo::from(stream))
                    .await
                    .map_err(|e| e.to_string())?;
                exec.spawn(conn).detach();
                sender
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
            return Err(err.to_string());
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
                return Err(err.to_string());
            }
        };

        if super::try_follow_redirect(&mut url, &mut request, &incoming)
            .map_err(ToString::to_string)?
        {
            // The redirect body was not consumed, so this connection
            // cannot be reused for another request.
            continue;
        }

        let server_close = pool::wants_close(incoming.headers());
        let upgraded = incoming.status() == StatusCode::SWITCHING_PROTOCOLS;
        let response = Response::from_incoming(incoming, request.decompress)
            .await
            .map_err(|e| e.to_string());

        // The body has been read to the end, so the connection is idle and
        // safe to hand to a later request - unless either side asked for it
        // to be closed, or it was upgraded to another protocol.
        if response.is_ok() && !request_close && !server_close && !upgraded {
            if let Some(origin) = origin {
                pool.checkin(origin, sender);
            }
        }

        return response;
    }
}
