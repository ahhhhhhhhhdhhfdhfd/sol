use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

use mlua::prelude::*;

use crate::{
    lock,
    wire::{self, CHANNEL_MAX_DEPTH, WireValue},
};

/// A message queue that can be reached from several Lua VMs at once.
///
/// The receiver is single-consumer: concurrent `receive` calls are serialized
/// by the mutex and each message goes to exactly one of them.
struct ChannelShared {
    sender: Mutex<Option<Sender<WireValue>>>,
    receiver: Mutex<Receiver<WireValue>>,
}

impl ChannelShared {
    fn new() -> Arc<Self> {
        let (sender, receiver) = mpsc::channel();
        Arc::new(Self {
            sender: Mutex::new(Some(sender)),
            receiver: Mutex::new(receiver),
        })
    }
}

/// Process-wide registry backing named `thread.channel("name")` endpoints.
static SHARED_CHANNELS: OnceLock<Mutex<HashMap<String, Arc<ChannelShared>>>> = OnceLock::new();

fn shared_registry() -> &'static Mutex<HashMap<String, Arc<ChannelShared>>> {
    SHARED_CHANNELS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn shared_channel(name: &str) -> Arc<ChannelShared> {
    let mut registry = lock(shared_registry());
    Arc::clone(
        registry
            .entry(name.to_owned())
            .or_insert_with(ChannelShared::new),
    )
}

/// The `Channel` userdata: `send`, `receive`, `try_receive` and `close`.
#[derive(Clone)]
pub(crate) struct Channel {
    inner: Arc<ChannelShared>,
}

impl Channel {
    pub(crate) fn new() -> Self {
        Self {
            inner: ChannelShared::new(),
        }
    }

    pub(crate) fn shared(name: &str) -> Self {
        Self {
            inner: shared_channel(name),
        }
    }
}

/// Longest a single `receive` holds the shared receiver lock.
///
/// The receiver is single-consumer and shared behind a mutex, so a receive
/// that kept the lock for its whole (possibly unbounded) wait would starve
/// every other consumer, `try_receive` included. Releasing the lock between
/// slices keeps a second consumer responsive without changing delivery:
/// each message still goes to exactly one receiver.
const RECEIVE_SLICE: Duration = Duration::from_millis(10);

fn receive_sliced(inner: &ChannelShared, timeout: Option<Duration>) -> Option<WireValue> {
    let mut remaining = timeout;
    loop {
        let wait = remaining.map_or(RECEIVE_SLICE, |left| left.min(RECEIVE_SLICE));
        let slice_start = Instant::now();
        let receiver = lock(&inner.receiver);
        match receiver.recv_timeout(wait) {
            Ok(value) => return Some(value),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => {
                // Release the queue before the final non-blocking check.
                drop(receiver);
                let Some(left) = remaining.as_mut() else {
                    continue;
                };
                // Remaining time, never Instant + Duration: an absurd timeout
                // must not overflow and panic.
                *left = left.saturating_sub(slice_start.elapsed());
                if left.is_zero() {
                    // A zero wait still checks the queue once, so a message
                    // that arrived meanwhile is not lost.
                    return lock(&inner.receiver).try_recv().ok();
                }
            }
        }
    }
}

fn timeout_duration(seconds: f64) -> LuaResult<Duration> {
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(LuaError::runtime(
            "receive timeout must be a finite, non-negative number of seconds",
        ));
    }
    Duration::try_from_secs_f64(seconds)
        .map_err(|_| LuaError::runtime("receive timeout is out of range"))
}

impl LuaUserData for Channel {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("send", |_, this, value: LuaValue| {
            let value = wire::to_wire(value, CHANNEL_MAX_DEPTH).map_err(LuaError::runtime)?;
            let sender = lock(&this.inner.sender);
            let Some(sender) = sender.as_ref() else {
                return Err(LuaError::runtime("channel is closed"));
            };
            sender
                .send(value)
                .map_err(|_| LuaError::runtime("channel is closed"))
        });

        methods.add_method("receive", |lua, this, timeout: Option<f64>| {
            let timeout = match timeout {
                Some(seconds) => Some(timeout_duration(seconds)?),
                None => None,
            };
            match receive_sliced(&this.inner, timeout) {
                Some(value) => wire::from_wire(lua, &value),
                None => Ok(LuaValue::Nil),
            }
        });

        methods.add_method("try_receive", |lua, this, ()| {
            let receiver = lock(&this.inner.receiver);
            match receiver.try_recv() {
                Ok(value) => wire::from_wire(lua, &value),
                Err(_) => Ok(LuaValue::Nil),
            }
        });

        methods.add_method("close", |_, this, ()| {
            let mut sender = lock(&this.inner.sender);
            *sender = None;
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique(prefix: &str) -> String {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        format!(
            "{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )
    }

    #[test]
    fn round_trips_values_inside_one_vm() {
        let lua = Lua::new();
        let channel = lua.create_userdata(Channel::new()).unwrap();
        lua.globals().set("ch", channel).unwrap();
        let (one, two, three, nested): (f64, String, bool, f64) = lua
            .load(
                r#"
                ch:send({ 1, "two", true, nested = { 3.5 } })
                local message = ch:receive()
                return message[1], message[2], message[3], message.nested[1]
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(one, 1.0);
        assert_eq!(two, "two");
        assert!(three);
        assert_eq!(nested, 3.5);
    }

    #[test]
    fn receive_timeout_returns_nil() {
        let lua = Lua::new();
        let channel = lua.create_userdata(Channel::new()).unwrap();
        lua.globals().set("ch", channel).unwrap();
        let missing: LuaValue = lua.load("return ch:receive(0.01)").eval().unwrap();
        assert!(missing.is_nil());
    }

    #[test]
    fn try_receive_returns_nil_when_empty() {
        let lua = Lua::new();
        let channel = lua.create_userdata(Channel::new()).unwrap();
        lua.globals().set("ch", channel).unwrap();
        let missing: LuaValue = lua.load("return ch:try_receive()").eval().unwrap();
        assert!(missing.is_nil());
        lua.load("ch:send(9)").exec().unwrap();
        let got: f64 = lua.load("return ch:try_receive()").eval().unwrap();
        assert_eq!(got, 9.0);
    }

    #[test]
    fn named_channel_is_shared_between_vms() {
        let name = unique("channel");
        let first = Lua::new();
        let channel = first.create_userdata(Channel::shared(&name)).unwrap();
        first.globals().set("ch", channel).unwrap();
        first.load("ch:send('hello')").exec().unwrap();

        let second = Lua::new();
        let channel = second.create_userdata(Channel::shared(&name)).unwrap();
        second.globals().set("ch", channel).unwrap();
        let message: String = second.load("return ch:receive(1)").eval().unwrap();
        assert_eq!(message, "hello");
    }

    #[test]
    fn closed_channel_rejects_send_and_receive_returns_nil() {
        let lua = Lua::new();
        let channel = lua.create_userdata(Channel::new()).unwrap();
        lua.globals().set("ch", channel).unwrap();
        let (send_ok, received): (bool, LuaValue) = lua
            .load(
                r"
                ch:close()
                local send_ok = pcall(function() ch:send(1) end)
                return send_ok, ch:receive()
                ",
            )
            .eval()
            .unwrap();
        assert!(!send_ok);
        assert!(received.is_nil());
    }

    #[test]
    fn rejects_values_that_cannot_cross_vms() {
        let lua = Lua::new();
        let channel = lua.create_userdata(Channel::new()).unwrap();
        lua.globals().set("ch", channel).unwrap();
        assert!(lua.load("ch:send(function() end)").exec().is_err());
    }

    #[test]
    fn two_consumers_get_each_message_once() {
        let channel = Channel::new();
        {
            let sender = lock(&channel.inner.sender);
            let sender = sender.as_ref().unwrap();
            for index in 1..=200 {
                sender.send(WireValue::Number(index as f64)).unwrap();
            }
        }
        // Dropping the sender lets both consumers stop at the end of the queue.
        *lock(&channel.inner.sender) = None;

        let consumers: Vec<_> = (0..2)
            .map(|_| {
                let inner = Arc::clone(&channel.inner);
                std::thread::spawn(move || {
                    let mut seen = Vec::new();
                    while let Some(value) = receive_sliced(&inner, None) {
                        seen.push(value);
                    }
                    seen
                })
            })
            .collect();

        let mut numbers: Vec<i64> = consumers
            .into_iter()
            .flat_map(|consumer| consumer.join().unwrap())
            .map(|value| match value {
                WireValue::Number(number) => number as i64,
                other => panic!("unexpected value: {other:?}"),
            })
            .collect();
        numbers.sort_unstable();
        assert_eq!(numbers, (1..=200).collect::<Vec<_>>());
    }

    #[test]
    fn try_receive_is_not_starved_by_a_blocking_receive() {
        let channel = Channel::new();
        let blocked = {
            let inner = Arc::clone(&channel.inner);
            std::thread::spawn(move || receive_sliced(&inner, None))
        };
        std::thread::sleep(Duration::from_millis(20));

        let (probe_tx, probe_rx) = mpsc::channel();
        let probe = {
            let inner = Arc::clone(&channel.inner);
            std::thread::spawn(move || {
                let receiver = lock(&inner.receiver);
                let empty = receiver.try_recv().is_err();
                probe_tx.send(empty).unwrap();
            })
        };

        // A blocked receive must not hold the queue for more than one slice.
        let probe_result = probe_rx.recv_timeout(Duration::from_secs(2));

        // Release the blocked consumer and clean up either way.
        lock(&channel.inner.sender)
            .as_ref()
            .unwrap()
            .send(WireValue::Nil)
            .unwrap();
        assert_eq!(blocked.join().unwrap(), Some(WireValue::Nil));
        probe.join().unwrap();

        assert_eq!(probe_result, Ok(true));
    }

    #[test]
    fn zero_timeout_still_delivers_queued_messages() {
        let channel = Channel::new();
        lock(&channel.inner.sender)
            .as_ref()
            .unwrap()
            .send(WireValue::Number(5.0))
            .unwrap();
        assert_eq!(
            receive_sliced(&channel.inner, Some(Duration::ZERO)),
            Some(WireValue::Number(5.0))
        );
        assert_eq!(receive_sliced(&channel.inner, Some(Duration::ZERO)), None);
    }

    #[test]
    fn huge_timeouts_do_not_overflow() {
        let channel = Channel::new();
        lock(&channel.inner.sender)
            .as_ref()
            .unwrap()
            .send(WireValue::Number(5.0))
            .unwrap();
        // Instant + Duration would panic for this timeout.
        assert_eq!(
            receive_sliced(&channel.inner, Some(Duration::from_secs(u64::MAX))),
            Some(WireValue::Number(5.0))
        );
    }
}
