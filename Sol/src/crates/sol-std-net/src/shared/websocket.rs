use std::{
    error::Error,
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicBool, AtomicU16, Ordering},
    },
};

use async_lock::Mutex as AsyncMutex;
use async_tungstenite::tungstenite::{
    Message as TungsteniteMessage, Result as TungsteniteResult, Utf8Bytes,
    protocol::{CloseFrame, frame::coding::CloseCode},
};
use bstr::{BString, ByteSlice};
use futures::{
    Sink, SinkExt, Stream, StreamExt,
    stream::{SplitSink, SplitStream},
};
use hyper::body::Bytes;

use mlua::prelude::*;

/**
    The maximum length of a close reason, in bytes, per RFC 6455.
*/
const MAX_CLOSE_REASON_LEN: usize = 123;

#[derive(Debug, Clone)]
pub struct Websocket<T> {
    close_code_exists: Arc<AtomicBool>,
    close_code_value: Arc<AtomicU16>,
    close_reason: Arc<StdMutex<Option<String>>>,
    read_stream: Arc<AsyncMutex<SplitStream<T>>>,
    write_stream: Arc<AsyncMutex<SplitSink<T, TungsteniteMessage>>>,
}

impl<T> Websocket<T>
where
    T: Stream<Item = TungsteniteResult<TungsteniteMessage>> + Sink<TungsteniteMessage> + 'static,
    <T as Sink<TungsteniteMessage>>::Error: Into<Box<dyn Error + Send + Sync + 'static>>,
{
    fn get_close_code(&self) -> Option<u16> {
        if self.close_code_exists.load(Ordering::Relaxed) {
            Some(self.close_code_value.load(Ordering::Relaxed))
        } else {
            None
        }
    }

    fn set_close_code(&self, code: u16) {
        self.close_code_value.store(code, Ordering::Relaxed);
        self.close_code_exists.store(true, Ordering::Relaxed);
    }

    fn set_close_code_if_unset(&self, code: u16) {
        if !self.close_code_exists.load(Ordering::Relaxed) {
            self.set_close_code(code);
        }
    }

    fn get_close_reason(&self) -> Option<String> {
        self.close_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn set_close_reason_if_unset(&self, reason: impl Into<String>) {
        let reason = reason.into();
        if reason.is_empty() {
            return;
        }
        let mut guard = self
            .close_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_none() {
            *guard = Some(reason);
        }
    }

    pub async fn send(&self, msg: TungsteniteMessage) -> LuaResult<()> {
        if self.close_code_exists.load(Ordering::Relaxed) {
            return Err(LuaError::runtime("Socket has been closed"));
        }
        let mut ws = self.write_stream.lock().await;
        ws.send(msg).await.into_lua_err()
    }

    /**
        Sends a ping frame, returning as soon as it has been queued.

        Pong replies from the peer are handled automatically by the
        underlying websocket implementation and never surface to `next`.
    */
    pub async fn ping(&self, payload: Option<Vec<u8>>) -> LuaResult<()> {
        self.send(TungsteniteMessage::Ping(payload.unwrap_or_default().into()))
            .await
    }

    /**
        Returns the next data message, or `nil` once the socket is closed.

        Control frames (ping/pong) are handled internally and skipped. A close
        frame records the peer's close code and reason, and is also returned
        as `nil` - the close code is available through `closeCode`.
    */
    pub async fn next(&self) -> LuaResult<Option<TungsteniteMessage>> {
        let mut ws = self.read_stream.lock().await;
        loop {
            match ws.next().await {
                Some(Ok(TungsteniteMessage::Ping(_) | TungsteniteMessage::Pong(_))) => {
                    // Control frames are handled by tungstenite, keep reading
                    continue;
                }
                Some(Ok(TungsteniteMessage::Close(maybe_frame))) => {
                    // A close handshake frame carries the peer close code,
                    // or no code at all - which RFC 6455 defines as 1005.
                    let code = maybe_frame.as_ref().map_or(1005, |frame| frame.code.into());
                    self.set_close_code_if_unset(code);
                    if let Some(frame) = maybe_frame {
                        self.set_close_reason_if_unset(frame.reason.to_string());
                    }
                    return Ok(None);
                }
                Some(Ok(msg)) => return Ok(Some(msg)),
                // A transport-level error means the connection was lost
                // without a close handshake, which RFC 6455 defines as 1006.
                // The stream ending without a close handshake is also abnormal.
                Some(Err(_)) | None => break,
            }
        }
        self.set_close_code_if_unset(1006);
        Ok(None)
    }

    pub async fn close(&self, code: Option<u16>, reason: Option<String>) -> LuaResult<()> {
        if self.close_code_exists.load(Ordering::Relaxed) {
            return Err(LuaError::runtime("Socket has already been closed"));
        }

        let code = match code {
            Some(code) if (1000..=4999).contains(&code) => code,
            Some(code) => {
                return Err(LuaError::runtime(format!(
                    "Close code must be between 1000 and 4999, got {code}"
                )));
            }
            None => u16::from(CloseCode::Normal),
        };

        let reason = reason.unwrap_or_default();
        if reason.len() > MAX_CLOSE_REASON_LEN {
            return Err(LuaError::runtime(format!(
                "Close reason must be at most {MAX_CLOSE_REASON_LEN} bytes, got {}",
                reason.len()
            )));
        }

        // Record the code and reason we closed with so `closeCode` and
        // `closeReason` reflect the closure even if `next` is never called
        self.set_close_code_if_unset(code);
        self.set_close_reason_if_unset(reason.clone());

        // `send` rejects everything once a close code has been recorded
        let mut ws = self.write_stream.lock().await;
        ws.send(TungsteniteMessage::Close(Some(CloseFrame {
            code: CloseCode::from(code),
            reason: reason.into(),
        })))
        .await
        .into_lua_err()?;

        ws.close().await.into_lua_err()
    }
}

impl<T> From<T> for Websocket<T>
where
    T: Stream<Item = TungsteniteResult<TungsteniteMessage>> + Sink<TungsteniteMessage> + 'static,
    <T as Sink<TungsteniteMessage>>::Error: Into<Box<dyn Error + Send + Sync + 'static>>,
{
    fn from(value: T) -> Self {
        let (write, read) = value.split();

        Self {
            close_code_exists: Arc::new(AtomicBool::new(false)),
            close_code_value: Arc::new(AtomicU16::new(0)),
            close_reason: Arc::new(StdMutex::new(None)),
            read_stream: Arc::new(AsyncMutex::new(read)),
            write_stream: Arc::new(AsyncMutex::new(write)),
        }
    }
}

impl<T> LuaUserData for Websocket<T>
where
    T: Stream<Item = TungsteniteResult<TungsteniteMessage>> + Sink<TungsteniteMessage> + 'static,
    <T as Sink<TungsteniteMessage>>::Error: Into<Box<dyn Error + Send + Sync + 'static>>,
{
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("closeCode", |_, this| Ok(this.get_close_code()));
        fields.add_field_method_get("closeReason", |_, this| Ok(this.get_close_reason()));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("isClosed", |_, this, (): ()| {
            Ok(this.close_code_exists.load(Ordering::Relaxed))
        });
        methods.add_method("is_closed", |_, this, (): ()| {
            Ok(this.close_code_exists.load(Ordering::Relaxed))
        });

        methods.add_async_method(
            "close",
            |_, this, (code, reason): (Option<u16>, Option<LuaString>)| async move {
                let reason = reason
                    .map(|reason| reason.to_str().map(|s| s.to_string()))
                    .transpose()?;
                this.close(code, reason).await
            },
        );

        methods.add_async_method(
            "send",
            |_, this, (string, as_binary): (Option<BString>, Option<bool>)| async move {
                let string = string.unwrap_or_default();
                this.send(if as_binary.unwrap_or_default() {
                    TungsteniteMessage::Binary(Bytes::from(string.to_vec()))
                } else {
                    let s = string.to_str().into_lua_err()?;
                    TungsteniteMessage::Text(Utf8Bytes::from(s))
                })
                .await
            },
        );

        methods.add_async_method("ping", |_, this, payload: Option<BString>| async move {
            this.ping(payload.map(|payload| payload.to_vec())).await
        });

        methods.add_async_method("next", |lua, this, (): ()| async move {
            // NOTE: The close code (including 1006 for abnormal closure)
            // is recorded inside `Websocket::next`, which also returns
            // `None` once the socket is closed for any reason.
            match this.next().await? {
                Some(TungsteniteMessage::Binary(bin)) => {
                    Ok(LuaValue::String(lua.create_string(bin)?))
                }
                Some(TungsteniteMessage::Text(txt)) => {
                    Ok(LuaValue::String(lua.create_string(txt)?))
                }
                // Close and any other control frames are not data messages
                Some(_) | None => Ok(LuaValue::Nil),
            }
        });
    }
}
