use std::{
    future::Future,
    io::{Error, ErrorKind, Result},
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use async_channel::{Receiver, Sender, unbounded};
use async_net::UdpSocket;
use bstr::BString;
use mlua::prelude::*;

use crate::shared::tcp::{
    NO_TIMEOUT, address_table, timeout_from_millis, timeout_from_seconds, timeout_to_millis,
};

/**
    The largest datagram a UDP socket can carry, used to cap receive buffers.
*/
const MAX_DATAGRAM_SIZE: usize = 65535;

/**
    The default receive buffer size, matching the TCP stream default.
*/
const DEFAULT_BUFFER_SIZE: usize = 1024;

/**
    Result of racing an I/O operation against a close notification and a timer.
*/
enum IoOutcome<T> {
    Ready(T),
    Closed,
    TimedOut,
}

/**
    Polls `future` first, then gives up when the socket is closed or the
    optional timeout elapses - a ready future always wins over a zero timeout.
*/
async fn race_io<T, F>(future: F, timeout: Option<Duration>, close: &Receiver<()>) -> IoOutcome<T>
where
    F: Future<Output = T>,
{
    let closed = async {
        close.recv().await.ok();
        IoOutcome::Closed
    };
    let combined = futures_lite::future::or(async { IoOutcome::Ready(future.await) }, closed);

    match timeout {
        None => combined.await,
        Some(timeout) => {
            let timer = async_io::Timer::after(timeout);
            let timed_out = async {
                timer.await;
                IoOutcome::TimedOut
            };
            futures_lite::future::race(combined, timed_out).await
        }
    }
}

/**
    A UDP socket.

    The inner socket lives behind a mutex so `close` can drop it even while a
    receive is in flight (the in-flight operation keeps its own handle until
    it is interrupted by the close notification, or returns).
*/
#[derive(Debug, Clone)]
pub struct Udp {
    inner: Arc<Mutex<Option<UdpSocket>>>,
    peer: Arc<Mutex<Option<SocketAddr>>>,
    closed: Arc<AtomicBool>,
    close_sender: Sender<()>,
    close_wait: Receiver<()>,
    read_timeout: Arc<AtomicU64>,
    write_timeout: Arc<AtomicU64>,
    local_addr: Option<SocketAddr>,
}

impl Udp {
    pub async fn bind(address: SocketAddr) -> Result<Self> {
        let socket = UdpSocket::bind(address).await?;
        let local_addr = socket.local_addr().ok();
        let (close_sender, close_wait) = unbounded();

        Ok(Self {
            inner: Arc::new(Mutex::new(Some(socket))),
            peer: Arc::new(Mutex::new(None)),
            closed: Arc::new(AtomicBool::new(false)),
            close_sender,
            close_wait,
            read_timeout: Arc::new(AtomicU64::new(NO_TIMEOUT)),
            write_timeout: Arc::new(AtomicU64::new(NO_TIMEOUT)),
            local_addr,
        })
    }

    fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        value
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn take_socket(&self) -> Option<UdpSocket> {
        Self::lock(&self.inner).take()
    }

    fn return_socket(&self, socket: UdpSocket) {
        if self.closed.load(Ordering::SeqCst) {
            // Dropping closes the socket.
            return;
        }

        let mut slot = Self::lock(&self.inner);
        if slot.is_none() && !self.closed.load(Ordering::SeqCst) {
            *slot = Some(socket);
        }
    }

    fn pending_error() -> Error {
        Error::new(
            ErrorKind::WouldBlock,
            "another operation is already pending",
        )
    }

    fn closed_error() -> Error {
        Error::new(ErrorKind::NotConnected, "socket has been closed")
    }

    fn timed_out_error() -> Error {
        Error::new(ErrorKind::TimedOut, "operation timed out")
    }

    fn read_timeout(&self) -> Option<Duration> {
        timeout_from_millis(self.read_timeout.load(Ordering::Relaxed))
    }

    fn write_timeout(&self) -> Option<Duration> {
        timeout_from_millis(self.write_timeout.load(Ordering::Relaxed))
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) {
        self.read_timeout
            .store(timeout_to_millis(timeout), Ordering::Relaxed);
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) {
        self.write_timeout
            .store(timeout_to_millis(timeout), Ordering::Relaxed);
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }

    pub fn peer_addr(&self) -> Option<SocketAddr> {
        *Self::lock(&self.peer)
    }

    /**
        Sets the default destination for `send` and `receive`.
    */
    pub async fn connect(&self, host: String, port: u16) -> Result<()> {
        if self.is_closed() {
            return Err(Self::closed_error());
        }
        let Some(socket) = self.take_socket() else {
            return Err(Self::pending_error());
        };

        let outcome = race_io(
            socket.connect((host.as_str(), port)),
            self.write_timeout(),
            &self.close_wait,
        )
        .await;
        let peer = socket.peer_addr().ok();
        self.return_socket(socket);

        match outcome {
            IoOutcome::Ready(result) => {
                result?;
                if let Some(peer) = peer {
                    *Self::lock(&self.peer) = Some(peer);
                }
                Ok(())
            }
            IoOutcome::Closed => Err(Self::closed_error()),
            IoOutcome::TimedOut => Err(Self::timed_out_error()),
        }
    }

    /**
        Sends one datagram to the connected peer.
    */
    pub async fn send(&self, data: Vec<u8>) -> Result<usize> {
        if self.is_closed() {
            return Err(Self::closed_error());
        }
        if self.peer_addr().is_none() {
            return Err(Error::new(
                ErrorKind::NotConnected,
                "socket is not connected - call connect first or use sendTo",
            ));
        }
        let Some(socket) = self.take_socket() else {
            return Err(Self::pending_error());
        };

        let outcome = race_io(socket.send(&data), self.write_timeout(), &self.close_wait).await;
        self.return_socket(socket);

        match outcome {
            IoOutcome::Ready(result) => result,
            IoOutcome::Closed => Err(Self::closed_error()),
            IoOutcome::TimedOut => Err(Self::timed_out_error()),
        }
    }

    /**
        Sends one datagram to the given host and port.
    */
    pub async fn send_to(&self, data: Vec<u8>, host: String, port: u16) -> Result<usize> {
        if self.is_closed() {
            return Err(Self::closed_error());
        }
        let Some(socket) = self.take_socket() else {
            return Err(Self::pending_error());
        };

        let outcome = race_io(
            socket.send_to(&data, (host.as_str(), port)),
            self.write_timeout(),
            &self.close_wait,
        )
        .await;
        self.return_socket(socket);

        match outcome {
            IoOutcome::Ready(result) => result,
            IoOutcome::Closed => Err(Self::closed_error()),
            IoOutcome::TimedOut => Err(Self::timed_out_error()),
        }
    }

    /**
        Receives one datagram, from any source when not connected.

        Uses `recv_from` internally so it also works on unconnected sockets
        on platforms where `recv` requires a connected socket.

        Returns `Ok(None)` when the socket is closed or the read timeout
        elapses.
    */
    pub async fn receive(&self, size: usize) -> Result<Option<Vec<u8>>> {
        if self.is_closed() {
            return Ok(None);
        }
        let Some(socket) = self.take_socket() else {
            return if self.is_closed() {
                Ok(None)
            } else {
                Err(Self::pending_error())
            };
        };

        let mut buf = vec![0; size];
        let outcome = race_io(
            socket.recv_from(&mut buf),
            self.read_timeout(),
            &self.close_wait,
        )
        .await;
        self.return_socket(socket);

        match outcome {
            IoOutcome::Ready(result) => {
                let (read, _address) = result?;
                buf.truncate(read);
                Ok(Some(buf))
            }
            IoOutcome::Closed | IoOutcome::TimedOut => Ok(None),
        }
    }

    /**
        Receives one datagram and the address it came from.

        Returns `Ok(None)` when the socket is closed or the read timeout
        elapses.
    */
    pub async fn receive_from(&self, size: usize) -> Result<Option<(Vec<u8>, SocketAddr)>> {
        if self.is_closed() {
            return Ok(None);
        }
        let Some(socket) = self.take_socket() else {
            return if self.is_closed() {
                Ok(None)
            } else {
                Err(Self::pending_error())
            };
        };

        let mut buf = vec![0; size];
        let outcome = race_io(
            socket.recv_from(&mut buf),
            self.read_timeout(),
            &self.close_wait,
        )
        .await;
        self.return_socket(socket);

        match outcome {
            IoOutcome::Ready(result) => {
                let (read, address) = result?;
                buf.truncate(read);
                Ok(Some((buf, address)))
            }
            IoOutcome::Closed | IoOutcome::TimedOut => Ok(None),
        }
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.close_sender.try_send(()).ok();
        self.close_sender.close();
        Self::lock(&self.inner).take();
    }
}

impl LuaUserData for Udp {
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
        fields.add_field_method_get("remoteIp", |_, this| {
            Ok(this.peer_addr().map(|address| address.ip().to_string()))
        });
        fields.add_field_method_get("remotePort", |_, this| {
            Ok(this.peer_addr().map(|address| address.port()))
        });
        fields.add_field_method_get("remoteAddress", |_, this| {
            Ok(this.peer_addr().map(|address| address.to_string()))
        });
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_async_method("connect", |_, this, (host, port): (String, u16)| {
            let this = this.clone();
            async move { this.connect(host, port).await.into_lua_err() }
        });
        methods.add_async_method("send", |_, this, data: BString| {
            let this = this.clone();
            let data = data.to_vec();
            async move { this.send(data).await.into_lua_err() }
        });
        methods.add_async_method(
            "sendTo",
            |_, this, (data, host, port): (BString, String, u16)| {
                let this = this.clone();
                let data = data.to_vec();
                async move { this.send_to(data, host, port).await.into_lua_err() }
            },
        );
        methods.add_async_method("receive", |lua, this, size: Option<usize>| {
            let this = this.clone();
            let size = size.unwrap_or(DEFAULT_BUFFER_SIZE).min(MAX_DATAGRAM_SIZE);
            async move {
                match this.receive(size).await.into_lua_err()? {
                    Some(bytes) => Ok(LuaValue::String(lua.create_string(bytes)?)),
                    None => Ok(LuaValue::Nil),
                }
            }
        });
        methods.add_async_method("receiveFrom", |lua, this, size: Option<usize>| {
            let this = this.clone();
            let size = size.unwrap_or(DEFAULT_BUFFER_SIZE).min(MAX_DATAGRAM_SIZE);
            async move {
                match this.receive_from(size).await.into_lua_err()? {
                    Some((bytes, address)) => Ok((
                        LuaValue::String(lua.create_string(bytes)?),
                        address_table(&lua, Some(address))?,
                    )),
                    None => Ok((LuaValue::Nil, LuaValue::Nil)),
                }
            }
        });

        methods.add_method("getsockname", |lua, this, (): ()| {
            address_table(lua, this.local_addr())
        });
        methods.add_method("getpeername", |lua, this, (): ()| {
            address_table(lua, this.peer_addr())
        });

        methods.add_method("settimeout", |_, this, seconds: Option<f64>| {
            let timeout = timeout_from_seconds(seconds)?;
            this.set_read_timeout(timeout);
            this.set_write_timeout(timeout);
            Ok(())
        });
        methods.add_method("gettimeout", |lua, this, (): ()| {
            let table = lua.create_table()?;
            table.set("read", this.read_timeout().map(|t| t.as_secs_f64()))?;
            table.set("write", this.write_timeout().map(|t| t.as_secs_f64()))?;
            Ok(table)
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
    fn ready_operation_wins_over_zero_timeout() {
        let (_sender, receiver) = unbounded::<()>();
        let outcome =
            futures_lite::future::block_on(race_io(async { 42 }, Some(Duration::ZERO), &receiver));
        assert!(matches!(outcome, IoOutcome::Ready(42)));
    }

    #[test]
    fn pending_operation_times_out() {
        let (_sender, receiver) = unbounded::<()>();
        let outcome = futures_lite::future::block_on(race_io(
            std::future::pending::<i32>(),
            Some(Duration::ZERO),
            &receiver,
        ));
        assert!(matches!(outcome, IoOutcome::TimedOut));
    }
}
