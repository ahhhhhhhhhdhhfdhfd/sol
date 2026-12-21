use std::{
    future::Future,
    io::{Error, ErrorKind},
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use async_lock::Mutex as AsyncMutex;
use bstr::BString;
use futures::{
    io::{ReadHalf, WriteHalf},
    prelude::*,
};

use mlua::prelude::*;

use crate::client::stream::MaybeTlsStream;

const DEFAULT_BUFFER_SIZE: usize = 1024;

/**
    Sentinel stored in the timeout atomics for "no timeout".
*/
pub(crate) const NO_TIMEOUT: u64 = u64::MAX;

pub(crate) fn timeout_from_millis(millis: u64) -> Option<Duration> {
    (millis != NO_TIMEOUT).then(|| Duration::from_millis(millis))
}

pub(crate) fn timeout_to_millis(timeout: Option<Duration>) -> u64 {
    timeout.map_or(NO_TIMEOUT, |timeout| {
        u64::try_from(timeout.as_millis()).unwrap_or(NO_TIMEOUT - 1)
    })
}

/**
    Converts an optional Lua timeout, in seconds, into a duration.

    `nil` means "no timeout"; negative, NaN and infinite values are rejected
    rather than silently clamped, since `Duration::from_secs_f64` panics on
    them.
*/
pub(crate) fn timeout_from_seconds(seconds: Option<f64>) -> LuaResult<Option<Duration>> {
    match seconds {
        None => Ok(None),
        Some(seconds) => Duration::try_from_secs_f64(seconds).map(Some).map_err(|_| {
            LuaError::RuntimeError(format!(
                "timeout must be a finite, non-negative number of seconds, got {seconds}"
            ))
        }),
    }
}

/**
    Awaits a future, giving up with `TimedOut` once the optional timeout ends.

    A zero timeout still lets an already-ready future win, because the wrapped
    future is polled before the timer.
*/
pub(crate) async fn with_timeout<T, F>(timeout: Option<Duration>, future: F) -> Result<T, Error>
where
    F: Future<Output = Result<T, Error>>,
{
    match timeout {
        None => future.await,
        Some(timeout) => {
            let timer = async_io::Timer::after(timeout);
            let result = futures_lite::future::or(async { Some(future.await) }, async {
                timer.await;
                None
            })
            .await;
            match result {
                Some(result) => result,
                None => Err(Error::new(ErrorKind::TimedOut, "operation timed out")),
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Tcp {
    local_addr: Arc<Option<SocketAddr>>,
    remote_addr: Arc<Option<SocketAddr>>,
    read_half: Arc<AsyncMutex<ReadHalf<MaybeTlsStream>>>,
    write_half: Arc<AsyncMutex<WriteHalf<MaybeTlsStream>>>,
    read_timeout: Arc<AtomicU64>,
    write_timeout: Arc<AtomicU64>,
    closed: Arc<AtomicBool>,
}

impl Tcp {
    async fn read(&self, size: usize) -> Result<Option<Vec<u8>>, Error> {
        if size == 0 {
            return Ok(Some(Vec::new()));
        }

        let timeout = self.read_timeout();
        let mut buf = vec![0; size];

        let mut handle = self.read_half.lock().await;
        let read = with_timeout(timeout, handle.read(&mut buf)).await?;
        drop(handle);

        if read == 0 {
            // EOF: the peer will never send again.
            self.closed.store(true, Ordering::Relaxed);
            return Ok(None);
        }

        buf.truncate(read);

        Ok(Some(buf))
    }

    /**
        Reads until the peer closes the stream, the stream is closed, or a
        read timeout fires.
    */
    async fn read_all(&self) -> Result<Vec<u8>, Error> {
        // Every chunked read allocates its buffer; 64 KiB cuts the number
        // of round trips and allocations for large payloads by 64x.
        const READ_ALL_CHUNK: usize = 64 * 1024;
        let mut out = Vec::new();
        while let Some(chunk) = self.read(READ_ALL_CHUNK).await? {
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    async fn write(&self, data: Vec<u8>) -> Result<(), Error> {
        let timeout = self.write_timeout();
        let mut handle = self.write_half.lock().await;

        with_timeout(timeout, handle.write_all(&data)).await
    }

    async fn close(&self) -> Result<(), Error> {
        self.closed.store(true, Ordering::Relaxed);
        let mut handle = self.write_half.lock().await;

        handle.close().await?;

        Ok(())
    }

    fn local_address(&self) -> Option<SocketAddr> {
        *self.local_addr
    }

    fn remote_address(&self) -> Option<SocketAddr> {
        *self.remote_addr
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

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}

impl<T> From<T> for Tcp
where
    T: Into<MaybeTlsStream>,
{
    fn from(value: T) -> Self {
        let stream = value.into();

        let local_addr = stream.local_addr().ok();
        let remote_addr = stream.remote_addr().ok();

        let (read, write) = stream.split();

        Self {
            local_addr: Arc::new(local_addr),
            remote_addr: Arc::new(remote_addr),
            read_half: Arc::new(AsyncMutex::new(read)),
            write_half: Arc::new(AsyncMutex::new(write)),
            read_timeout: Arc::new(AtomicU64::new(NO_TIMEOUT)),
            write_timeout: Arc::new(AtomicU64::new(NO_TIMEOUT)),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub(crate) fn address_table(lua: &Lua, address: Option<SocketAddr>) -> LuaResult<LuaValue> {
    match address {
        Some(address) => {
            let table = lua.create_table()?;
            table.set("address", address.ip().to_string())?;
            table.set("port", address.port())?;
            table.set("family", crate::dns::family_name(address.ip()))?;
            Ok(LuaValue::Table(table))
        }
        None => Ok(LuaValue::Nil),
    }
}

impl LuaUserData for Tcp {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("localIp", |_, this| {
            Ok(this.local_address().map(|address| address.ip().to_string()))
        });
        fields.add_field_method_get("localPort", |_, this| {
            Ok(this.local_address().map(|address| address.port()))
        });
        fields.add_field_method_get("localAddress", |_, this| {
            Ok(this.local_address().map(|address| address.to_string()))
        });
        fields.add_field_method_get("remoteIp", |_, this| {
            Ok(this
                .remote_address()
                .map(|address| address.ip().to_string()))
        });
        fields.add_field_method_get("remotePort", |_, this| {
            Ok(this.remote_address().map(|address| address.port()))
        });
        fields.add_field_method_get("remoteAddress", |_, this| {
            Ok(this.remote_address().map(|address| address.to_string()))
        });
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_async_method("read", |lua, this, size: Option<usize>| {
            let this = this.clone();
            let size = size.unwrap_or(DEFAULT_BUFFER_SIZE);
            async move {
                match this.read(size).await.into_lua_err()? {
                    Some(bytes) => Ok(LuaValue::String(lua.create_string(bytes)?)),
                    None => Ok(LuaValue::Nil),
                }
            }
        });
        methods.add_async_method("readAll", |lua, this, (): ()| {
            let this = this.clone();
            async move {
                let bytes = this.read_all().await.into_lua_err()?;
                lua.create_string(bytes)
            }
        });
        methods.add_async_method("read_all", |lua, this, (): ()| {
            let this = this.clone();
            async move {
                let bytes = this.read_all().await.into_lua_err()?;
                lua.create_string(bytes)
            }
        });
        methods.add_async_method("write", |_, this, data: BString| {
            let this = this.clone();
            let data = data.to_vec();
            async move { this.write(data).await.into_lua_err() }
        });
        methods.add_async_method("close", |_, this, (): ()| {
            let this = this.clone();
            async move { this.close().await.into_lua_err() }
        });

        methods.add_method("getsockname", |lua, this, (): ()| {
            address_table(lua, this.local_address())
        });
        methods.add_method("getpeername", |lua, this, (): ()| {
            address_table(lua, this.remote_address())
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
        methods.add_method("setreadtimeout", |_, this, seconds: Option<f64>| {
            this.set_read_timeout(timeout_from_seconds(seconds)?);
            Ok(())
        });
        methods.add_method("getreadtimeout", |_, this, (): ()| {
            Ok(this.read_timeout().map(|t| t.as_secs_f64()))
        });
        methods.add_method("setwritetimeout", |_, this, seconds: Option<f64>| {
            this.set_write_timeout(timeout_from_seconds(seconds)?);
            Ok(())
        });
        methods.add_method("getwritetimeout", |_, this, (): ()| {
            Ok(this.write_timeout().map(|t| t.as_secs_f64()))
        });

        methods.add_method("isClosed", |_, this, (): ()| Ok(this.is_closed()));
        methods.add_method("is_closed", |_, this, (): ()| Ok(this.is_closed()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn millis_round_trip() {
        let timeout = Some(Duration::from_millis(1500));
        assert_eq!(timeout_from_millis(timeout_to_millis(timeout)), timeout);
        assert_eq!(timeout_to_millis(None), NO_TIMEOUT);
        assert_eq!(timeout_from_millis(NO_TIMEOUT), None);
    }

    #[test]
    fn seconds_convert_and_nil_clears() {
        assert_eq!(timeout_from_seconds(None).unwrap(), None);
        assert_eq!(
            timeout_from_seconds(Some(1.5)).unwrap(),
            Some(Duration::from_secs_f64(1.5))
        );
        assert_eq!(
            timeout_from_seconds(Some(0.0)).unwrap(),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn negative_nan_and_infinite_seconds_are_rejected() {
        for seconds in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let err = timeout_from_seconds(Some(seconds)).unwrap_err();
            assert!(err.to_string().contains("timeout must be"), "{err}");
        }
    }
}
