//! Optional byte accounting below rustls. The worker provides its own policy.
use std::{
    cell::RefCell,
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

pub trait Observer: Send + Sync {
    fn delay(&self) -> Duration;
    fn received(&self, bytes: usize);
    fn sent(&self, bytes: usize);
}

thread_local! {
    static OBSERVER: RefCell<Option<Arc<dyn Observer>>> = const { RefCell::new(None) };
}

/// Bind before upgrading on a dedicated single-thread session runtime.
pub fn bind(observer: Arc<dyn Observer>) {
    OBSERVER.with(|slot| slot.replace(Some(observer)));
}

pub struct Metered<S> {
    inner: S,
    observer: Option<Arc<dyn Observer>>,
    sleep: Option<Pin<Box<Sleep>>>,
}

impl<S> Metered<S> {
    pub(crate) fn new(inner: S) -> Self {
        Self {
            inner,
            observer: OBSERVER.with(|slot| slot.borrow().clone()),
            sleep: None,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Metered<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let Some(observer) = &this.observer else {
            return Pin::new(&mut this.inner).poll_read(cx, buf);
        };
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        loop {
            if let Some(timer) = &mut this.sleep {
                std::task::ready!(timer.as_mut().poll(cx));
                this.sleep = None;
            }
            let delay = observer.delay();
            if delay.is_zero() {
                break;
            }
            this.sleep = Some(Box::pin(tokio::time::sleep(delay)));
        }
        let before = buf.filled().len();
        std::task::ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
        observer.received(buf.filled().len() - before);
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Metered<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let n = std::task::ready!(Pin::new(&mut self.inner).poll_write(cx, buf))?;
        if let Some(observer) = &self.observer {
            observer.sent(n);
        }
        Poll::Ready(Ok(n))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
