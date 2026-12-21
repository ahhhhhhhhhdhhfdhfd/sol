use std::{
    io::{Error, ErrorKind, Result},
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use async_channel::{Receiver, Sender, unbounded};
use async_net::{TcpListener as AsyncTcpListener, TcpStream};
use mlua::prelude::*;

use crate::shared::tcp::{Tcp, timeout_from_seconds};

/**
    How an `accept` call treats its optional timeout.
*/
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AcceptMode {
    /** No timeout: wait for the next connection. */
    Block,
    /** Zero timeout: poll once, return `nil` if nothing is pending. */
    Poll,
    /** Positive timeout: wait at most this long. */
    Wait,
}

fn accept_mode(timeout: Option<Duration>) -> AcceptMode {
    match timeout {
        None => AcceptMode::Block,
        Some(timeout) if timeout.is_zero() => AcceptMode::Poll,
        Some(_) => AcceptMode::Wait,
    }
}

/**
    Result of racing an accept against a close notification and a timer.
*/
enum AcceptOutcome {
    Accepted(Result<(TcpStream, SocketAddr)>),
    Closed,
    TimedOut,
}

/**
    A listening TCP socket.

    The inner listener lives behind a mutex so `close` can drop it even while
    an `accept` is in flight (the in-flight accept keeps its own handle until
    it is interrupted by the close notification, or returns).
*/
#[derive(Debug, Clone)]
pub struct TcpListener {
    inner: Arc<Mutex<Option<AsyncTcpListener>>>,
    closed: Arc<AtomicBool>,
    close_sender: Sender<()>,
    close_wait: Receiver<()>,
    local_addr: Option<SocketAddr>,
}

impl TcpListener {
    pub async fn bind(address: SocketAddr) -> Result<Self> {
        let listener = AsyncTcpListener::bind(address).await?;
        let local_addr = listener.local_addr().ok();
        let (close_sender, close_wait) = unbounded();

        Ok(Self {
            inner: Arc::new(Mutex::new(Some(listener))),
            closed: Arc::new(AtomicBool::new(false)),
            close_sender,
            close_wait,
            local_addr,
        })
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, Option<AsyncTcpListener>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn take_listener(&self) -> Option<AsyncTcpListener> {
        self.lock_inner().take()
    }

    fn return_listener(&self, listener: AsyncTcpListener) {
        if self.closed.load(Ordering::SeqCst) {
            // Dropping closes the socket.
            return;
        }

        let mut slot = self.lock_inner();
        if slot.is_none() && !self.closed.load(Ordering::SeqCst) {
            *slot = Some(listener);
        }
    }

    /**
        Accepts one connection.

        Returns `Ok(None)` when the timeout elapses, when the listener is
        closed, or when a poll (`timeout` of zero) finds nothing pending.
    */
    pub async fn accept(&self, timeout: Option<Duration>) -> Result<Option<Tcp>> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(None);
        }

        let Some(listener) = self.take_listener() else {
            return if self.closed.load(Ordering::SeqCst) {
                Ok(None)
            } else {
                Err(Error::new(
                    ErrorKind::WouldBlock,
                    "another accept is already pending",
                ))
            };
        };

        let result = accept_with_timeout(&listener, timeout, &self.close_wait).await;
        self.return_listener(listener);

        result.map(|stream| stream.map(Tcp::from))
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.close_sender.try_send(()).ok();
        self.lock_inner().take();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }
}

async fn accept_with_timeout(
    listener: &AsyncTcpListener,
    timeout: Option<Duration>,
    close: &Receiver<()>,
) -> Result<Option<TcpStream>> {
    let mode = accept_mode(timeout);

    if mode == AcceptMode::Poll {
        return futures_lite::future::poll_once(listener.accept())
            .await
            .transpose()
            .map(|accepted| accepted.map(|(stream, _)| stream));
    }

    let accepted = async { AcceptOutcome::Accepted(listener.accept().await) };
    let closed = async {
        close.recv().await.ok();
        AcceptOutcome::Closed
    };

    let outcome = if mode == AcceptMode::Wait {
        let timer = async_io::Timer::after(timeout.unwrap_or_default());
        let timed_out = async {
            timer.await;
            AcceptOutcome::TimedOut
        };
        futures_lite::future::race(futures_lite::future::or(accepted, closed), timed_out).await
    } else {
        futures_lite::future::or(accepted, closed).await
    };

    match outcome {
        AcceptOutcome::Accepted(result) => result.map(|(stream, _)| Some(stream)),
        AcceptOutcome::Closed | AcceptOutcome::TimedOut => Ok(None),
    }
}

impl LuaUserData for TcpListener {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("localIp", |_, this| {
            Ok(this.local_addr().map(|address| address.ip().to_string()))
        });
        fields.add_field_method_get("localPort", |_, this| {
            Ok(this.local_addr().map(|address| address.port()))
        });
        fields.add_field_method_get("localAddress", |_, this| {
            Ok(this.local_addr().map(|address| address.to_string()))
        });
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_async_method("accept", |_, this, timeout: Option<f64>| {
            let this = this.clone();
            async move {
                let timeout = timeout_from_seconds(timeout)?;
                this.accept(timeout).await.into_lua_err()
            }
        });

        methods.add_method("close", |_, this, (): ()| {
            this.close();
            Ok(())
        });
        methods.add_method("isClosed", |_, this, (): ()| Ok(this.is_closed()));
        methods.add_method("is_closed", |_, this, (): ()| Ok(this.is_closed()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_mode_classifies_timeouts() {
        assert_eq!(accept_mode(None), AcceptMode::Block);
        assert_eq!(accept_mode(Some(Duration::ZERO)), AcceptMode::Poll);
        assert_eq!(
            accept_mode(Some(Duration::from_millis(1))),
            AcceptMode::Wait
        );
    }
}
