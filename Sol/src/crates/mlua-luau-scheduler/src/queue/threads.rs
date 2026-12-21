#![allow(clippy::inline_always)]

use std::{cell::RefCell, rc::Rc};

use mlua::prelude::*;

use crate::{threads::ThreadId, traits::IntoLuaThread};

use crate::events::MultiEvent;

#[derive(Debug)]
struct ThreadQueueInner {
    queue: RefCell<Vec<(LuaThread, LuaMultiValue)>>,
    event: MultiEvent,
}

impl ThreadQueueInner {
    fn new() -> Self {
        Self {
            queue: RefCell::new(Vec::new()),
            event: MultiEvent::new(),
        }
    }
}

/**
    Queue for storing [`LuaThread`]s with associated arguments.

    Provides methods for pushing and draining the queue, as
    well as listening for new items being pushed to the queue.
*/
#[derive(Debug, Clone)]
pub(crate) struct ThreadQueue {
    inner: Rc<ThreadQueueInner>,
}

impl ThreadQueue {
    pub fn new() -> Self {
        let inner = Rc::new(ThreadQueueInner::new());
        Self { inner }
    }

    #[inline]
    pub fn push_item(
        &self,
        lua: &Lua,
        thread: impl IntoLuaThread,
        args: impl IntoLuaMulti,
    ) -> LuaResult<ThreadId> {
        let thread = thread.into_lua_thread(lua)?;
        let args = args.into_lua_multi(lua)?;

        tracing::trace!("pushing item to queue with {} args", args.len());
        let id = ThreadId::from(&thread);

        self.inner.queue.borrow_mut().push((thread, args));
        self.inner.event.notify();

        Ok(id)
    }

    /**
        Drains all queued items into `out`, preserving FIFO order.

        `out` must be empty; it swaps places with the queue buffer, so the
        items are not moved element by element and both allocations are
        recycled (the queue keeps `out`'s old buffer for the next push
        cycle). Items pushed while `out` is being processed land in the
        queue and are picked up by the next drain, exactly as with
        `mem::take`.
    */
    #[inline(always)]
    pub fn drain_into(&self, out: &mut Vec<(LuaThread, LuaMultiValue)>) {
        let mut queue = self.inner.queue.borrow_mut();
        debug_assert!(out.is_empty(), "drain_into target must be empty");
        std::mem::swap(&mut *queue, out);
    }

    #[inline(always)]
    pub async fn wait_for_item(&self) {
        if self.inner.queue.borrow().is_empty() {
            self.inner.event.listen().await;
        }
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.inner.queue.borrow().is_empty()
    }
}
