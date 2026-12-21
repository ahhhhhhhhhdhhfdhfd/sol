use std::{cell::RefCell, pin::Pin, rc::Rc};

use futures_lite::prelude::*;

use crate::events::MultiEvent;

pub type LocalBoxFuture<'fut> = Pin<Box<dyn Future<Output = ()> + 'fut>>;

struct FuturesQueueInner<'fut> {
    queue: RefCell<Vec<LocalBoxFuture<'fut>>>,
    event: MultiEvent,
}

impl FuturesQueueInner<'_> {
    pub fn new() -> Self {
        Self {
            queue: RefCell::new(Vec::new()),
            event: MultiEvent::new(),
        }
    }
}

/**
    Queue for storing local futures.

    Provides methods for pushing and draining the queue, as
    well as listening for new items being pushed to the queue.
*/
#[derive(Clone)]
pub(crate) struct FuturesQueue<'fut> {
    inner: Rc<FuturesQueueInner<'fut>>,
}

impl<'fut> FuturesQueue<'fut> {
    pub fn new() -> Self {
        let inner = Rc::new(FuturesQueueInner::new());
        Self { inner }
    }

    pub fn push_item(&self, fut: impl Future<Output = ()> + 'fut) {
        self.inner.queue.borrow_mut().push(fut.boxed_local());
        self.inner.event.notify();
    }

    /**
        Drains all queued futures into `out`, preserving FIFO order.

        `out` must be empty; it swaps places with the queue buffer so the
        items are not moved element by element and both allocations are
        recycled for the next push / drain cycle.
    */
    pub fn drain_into(&self, out: &mut Vec<LocalBoxFuture<'fut>>) {
        let mut queue = self.inner.queue.borrow_mut();
        debug_assert!(out.is_empty(), "drain_into target must be empty");
        std::mem::swap(&mut *queue, out);
    }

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
