//! Bounded, fair work queue.
//!
//! Jobs wait in one FIFO per tenant; workers take from tenants in turn
//! (round robin), so one tenant uploading a thousand pages cannot starve the
//! others. The queue is bounded in pages: when full, `push` refuses and the
//! API answers 429 with a Retry-After.

use parking_lot::Mutex;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use tokio::sync::Notify;

pub struct FairQueue<T> {
    inner: Mutex<Inner<T>>,
    notify: Notify,
    capacity_pages: u32,
}

struct Inner<T> {
    queues: BTreeMap<String, VecDeque<(T, u32)>>,
    order: VecDeque<String>,
    pages: u32,
    closed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PushError {
    Full { queued_pages: u32 },
    Closed,
}

impl<T> FairQueue<T> {
    pub fn new(capacity_pages: u32) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                queues: BTreeMap::new(),
                order: VecDeque::new(),
                pages: 0,
                closed: false,
            }),
            notify: Notify::new(),
            capacity_pages,
        })
    }

    /// Adds a job of `pages` pages for `tenant`.
    pub fn push(&self, tenant: &str, job: T, pages: u32) -> Result<(), PushError> {
        let mut g = self.inner.lock();
        if g.closed {
            return Err(PushError::Closed);
        }
        if g.pages + pages > self.capacity_pages && g.pages > 0 {
            return Err(PushError::Full {
                queued_pages: g.pages,
            });
        }
        g.pages += pages;
        let q = g.queues.entry(tenant.to_string()).or_default();
        let was_empty = q.is_empty();
        q.push_back((job, pages));
        if was_empty {
            g.order.push_back(tenant.to_string());
        }
        drop(g);
        self.notify.notify_one();
        Ok(())
    }

    /// Takes the next job, round robin over tenants. Waits while empty;
    /// returns `None` once closed and drained.
    pub async fn pop(&self) -> Option<T> {
        loop {
            {
                let mut g = self.inner.lock();
                if let Some(tenant) = g.order.pop_front() {
                    let (job, pages, more) = {
                        let q = g.queues.get_mut(&tenant).expect("queue for tenant");
                        let (job, pages) = q.pop_front().expect("non-empty");
                        (job, pages, !q.is_empty())
                    };
                    g.pages -= pages;
                    if more {
                        g.order.push_back(tenant);
                    } else {
                        g.queues.remove(&tenant);
                    }
                    return Some(job);
                }
                if g.closed {
                    return None;
                }
            }
            self.notify.notified().await;
        }
    }

    pub fn queued_pages(&self) -> u32 {
        self.inner.lock().pages
    }

    pub fn close(&self) {
        self.inner.lock().closed = true;
        self.notify.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn round_robin_and_bounded() {
        let q = FairQueue::new(10);
        q.push("a", 1, 2).unwrap();
        q.push("a", 2, 2).unwrap();
        q.push("a", 3, 2).unwrap();
        q.push("b", 10, 2).unwrap();
        assert_eq!(q.push("c", 99, 5), Err(PushError::Full { queued_pages: 8 }));
        let order: Vec<i32> = vec![
            q.pop().await.unwrap(),
            q.pop().await.unwrap(),
            q.pop().await.unwrap(),
            q.pop().await.unwrap(),
        ];
        assert_eq!(order, vec![1, 10, 2, 3]);
        assert_eq!(q.queued_pages(), 0);
        q.close();
        assert_eq!(q.pop().await, None);
    }
}
