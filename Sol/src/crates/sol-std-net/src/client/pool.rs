use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use http_body_util::Full;
use hyper::{body::Bytes, client::conn::http1::SendRequest, header::HeaderMap};
use url::Url;

/**
    An HTTP/1 connection that can be reused for another request.
*/
pub type PooledSender = SendRequest<Full<Bytes>>;

/// Maximum number of idle connections kept per origin.
const MAX_IDLE_PER_ORIGIN: usize = 4;

/// Maximum number of idle connections kept across all origins.
const MAX_IDLE_TOTAL: usize = 16;

#[derive(Default)]
struct Idle {
    by_origin: HashMap<String, Vec<PooledSender>>,
    total: usize,
}

/**
    Pool of idle HTTP/1 connections, keyed by origin.

    Connections are checked out exclusively - a connection is either in
    the pool or owned by exactly one request, never both - so concurrent
    requests can never share a busy connection.
*/
#[derive(Default)]
pub struct HttpPool {
    idle: Mutex<Idle>,
}

impl HttpPool {
    /**
        Takes an idle connection for `origin`, dropping any that the peer
        closed while they were sitting in the pool.
    */
    pub fn checkout(&self, origin: &str) -> Option<PooledSender> {
        let mut idle = self.lock();
        let (result, dropped, empty) = {
            let Some(senders) = idle.by_origin.get_mut(origin) else {
                return None;
            };
            let mut result = None;
            let mut dropped = 0;
            while let Some(sender) = senders.pop() {
                dropped += 1;
                if !sender.is_closed() {
                    result = Some(sender);
                    break;
                }
            }
            (result, dropped, senders.is_empty())
        };
        idle.total -= dropped;
        if empty {
            idle.by_origin.remove(origin);
        }
        result
    }

    /**
        Returns a connection to the pool.

        Closed connections, and connections that would exceed the pool
        bounds, are dropped instead.
    */
    pub fn checkin(&self, origin: String, sender: PooledSender) {
        if sender.is_closed() {
            return;
        }
        let mut idle = self.lock();
        if idle.total >= MAX_IDLE_TOTAL {
            return;
        }
        let senders = idle.by_origin.entry(origin).or_default();
        if senders.len() >= MAX_IDLE_PER_ORIGIN {
            return;
        }
        senders.push(sender);
        idle.total += 1;
    }

    fn lock(&self) -> MutexGuard<'_, Idle> {
        // A panic elsewhere must not turn the pool into a permanent panic.
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/**
    Returns the pool key for a URL: scheme, host and port.
*/
pub fn origin_key(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    Some(format!("{}://{}:{}", url.scheme(), host, port))
}

/**
    Returns whether a header map asks for the connection to be closed.
*/
pub fn wants_close(headers: &HeaderMap) -> bool {
    headers
        .get(hyper::header::CONNECTION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("close"))
        })
}
