//! Wakes the UI thread when another thread queues work for it.
//!
//! The single-instance listener runs on its own thread and pushes startup
//! requests and agent queries into shared queues. Instead of polling those
//! queues on a timer, the listener signals this channel and the UI thread
//! drains them as soon as it is woken.

use futures::channel::mpsc;

/// The sending half, held by the thread that queues work.
#[derive(Clone, Debug)]
pub struct Wakeup {
    sender: mpsc::UnboundedSender<()>,
}

/// The receiving half the UI thread awaits.
#[derive(Debug)]
pub struct WakeupReceiver {
    receiver: mpsc::UnboundedReceiver<()>,
}

/// Creates a wakeup handle and the receiver the UI thread awaits.
#[must_use]
pub fn channel() -> (Wakeup, WakeupReceiver) {
    let (sender, receiver) = mpsc::unbounded();
    (Wakeup { sender }, WakeupReceiver { receiver })
}

impl Wakeup {
    /// Signals the UI thread; a closed channel means the window is gone.
    pub fn notify(&self) {
        let _ = self.sender.unbounded_send(());
    }
}

impl WakeupReceiver {
    /// Waits for the next signal, returning `false` when no sender remains.
    pub async fn wait(&mut self) -> bool {
        self.receiver.recv().await.is_ok()
    }

    /// Returns whether a signal is queued, or `None` when no sender remains.
    #[must_use]
    pub fn try_wait(&mut self) -> Option<bool> {
        match self.receiver.try_recv() {
            Ok(()) => Some(true),
            Err(mpsc::TryRecvError::Empty) => Some(false),
            Err(mpsc::TryRecvError::Closed) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::channel;

    #[test]
    fn notify_wakes_the_receiver() {
        let (wakeup, mut receiver) = channel();
        assert_eq!(receiver.try_wait(), Some(false));
        wakeup.notify();
        assert_eq!(receiver.try_wait(), Some(true));
    }

    #[test]
    fn dropping_the_sender_closes_the_channel() {
        let (wakeup, mut receiver) = channel();
        drop(wakeup);
        assert_eq!(receiver.try_wait(), None);
    }
}
