//! Cooperative cancellation shared by SFTP transfers and port forwards.

use std::sync::Arc;

use tokio::sync::watch;

/// Cloneable cancellation flag.
///
/// Calling [`CancelToken::cancel`] flips the flag for every clone and wakes
/// all tasks currently awaiting [`CancelToken::cancelled`]. Cancellation is
/// sticky: a token that has been cancelled stays cancelled.
///
/// ```
/// use rustyterm_ssh::CancelToken;
///
/// # async fn demo() {
/// let token = CancelToken::new();
/// assert!(!token.is_cancelled());
/// token.cancel();
/// assert!(token.is_cancelled());
/// token.cancelled().await; // returns immediately once cancelled
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct CancelToken {
    sender: Arc<watch::Sender<bool>>,
}

impl CancelToken {
    /// Creates a fresh, non-cancelled token.
    pub fn new() -> Self {
        let (sender, _receiver) = watch::channel(false);
        Self {
            sender: Arc::new(sender),
        }
    }

    /// Cancels the operation. Idempotent and safe to call from any task.
    pub fn cancel(&self) {
        self.sender.send_replace(true);
    }

    /// Returns `true` once [`CancelToken::cancel`] has been called.
    pub fn is_cancelled(&self) -> bool {
        *self.sender.borrow()
    }

    /// Resolves as soon as the token is cancelled.
    ///
    /// Safe to use in `tokio::select!`: dropping the future never loses a
    /// cancellation, because the state is stored in the channel itself.
    pub async fn cancelled(&self) {
        let mut receiver = self.sender.subscribe();
        if *receiver.borrow() {
            return;
        }
        // The sender lives in `self`, so `wait_for` can only fail if the
        // channel is closed, which cannot happen while `self` is alive.
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn cancel_wakes_all_waiters_and_is_sticky() {
        let token = CancelToken::new();
        let mut waiters = Vec::new();
        for _ in 0..4 {
            let clone = token.clone();
            waiters.push(tokio::spawn(async move { clone.cancelled().await }));
        }
        tokio::task::yield_now().await;
        token.cancel();
        for waiter in waiters {
            tokio::time::timeout(Duration::from_secs(1), waiter)
                .await
                .expect("waiter should finish")
                .expect("waiter should not panic");
        }
        assert!(token.is_cancelled());
        // Late waiters return immediately.
        let late = CancelToken::clone(&token);
        tokio::time::timeout(Duration::from_secs(1), late.cancelled())
            .await
            .expect("already-cancelled token resolves immediately");
    }
}
