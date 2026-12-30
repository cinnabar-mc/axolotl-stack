//! Async glue between a [`Transport`] and the sans-IO core.
//!
//! [`drive`] runs one join phase: `advance(now)`, write what it queued within
//! the phase deadline, then wait for a datagram until `poll_timeout` (the
//! deadline or a timer) and feed it to `handle_datagram`, until the phase
//! completes or fails. [`recv_raw`] and [`after_send`] do the same for a play
//! connection and its interval flush timer. [`now`] is the only clock: the
//! core receives Tokio's time as `std` instants.
//!
//! Writes and receives are cancel-safe: a transmit is only taken from the
//! connection after the transport reported capacity, and a receive is a
//! single `poll_recv`. A packet handed to a `send_*` method is queued before
//! the first await, so retrying a cancelled send queues it twice.

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::LazyLock;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use super::transport::{Datagram, Transport};
use crate::config::FlushMode;
#[cfg(any(feature = "server", feature = "client"))]
use crate::error::HandshakePhase;
use crate::error::{JolyneError, ProtocolError};
use crate::proto::conn::Connection;
#[cfg(any(feature = "server", feature = "client"))]
use crate::proto::phase::{Failure, Phase, Step};
use crate::proto::raw::RawPacket;

fn transport_error(error: impl std::error::Error + Send + Sync + 'static) -> JolyneError {
    JolyneError::transport(error)
}

/// The one clock of the async layer: the sans-IO core gets `std` instants,
/// read from Tokio's clock so they agree with the Tokio timers the driver
/// waits on (and with `tokio::time::pause` in tests).
pub(crate) fn now() -> Instant {
    #[cfg(test)]
    CLOCK_READS.set(CLOCK_READS.get() + 1);
    tokio::time::Instant::now().into_std()
}

#[cfg(test)]
thread_local! {
    pub(super) static CLOCK_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// When a packet is queued. Only the interval flush asks, so in the other modes it is just
/// some earlier time: a server queues too many packets to read the clock for each.
pub(crate) fn queued_at(conn: &Connection) -> Instant {
    static EARLIER: LazyLock<Instant> = LazyLock::new(Instant::now);
    match conn.flush_mode() {
        FlushMode::Interval(_) => now(),
        FlushMode::Immediate | FlushMode::Manual => *EARLIER,
    }
}

/// Writes every sealed batch to the transport and flushes it.
pub(crate) async fn flush_out<T: Transport>(
    transport: &mut T,
    conn: &mut Connection,
) -> Result<(), JolyneError> {
    if !conn.has_transmits() {
        return Ok(());
    }
    while conn.has_transmits() {
        poll_fn(|cx| Pin::new(&mut *transport).poll_send_ready(cx))
            .await
            .map_err(transport_error)?;
        // Taken only after the transport reported capacity (cancel safety).
        let Some(transmit) = conn.poll_transmit() else {
            break;
        };
        Pin::new(&mut *transport)
            .start_send(transmit)
            .map_err(transport_error)?;
        conn.transmit_accepted();
    }
    poll_fn(|cx| Pin::new(&mut *transport).poll_flush(cx))
        .await
        .map_err(transport_error)
}

/// Datagrams looked at for a last word after a write failed.
#[cfg(any(feature = "server", feature = "client"))]
const LAST_DATAGRAMS: usize = 64;

/// The `Disconnect` that already waits when a write failed. A peer that refuses a join
/// says why and closes; whoever was about to write learns of the end first, and would
/// report that instead of the reason. Nothing is waited for.
#[cfg(any(feature = "server", feature = "client"))]
fn last_word<T: Transport>(transport: &mut T, conn: &mut Connection) -> Option<JolyneError> {
    let mut cx = Context::from_waker(futures::task::noop_waker_ref());
    for _ in 0..LAST_DATAGRAMS {
        loop {
            match conn.next_packet() {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(error @ JolyneError::Disconnected(_)) => return Some(error),
                Err(_) => return None,
            }
        }
        match Pin::new(&mut *transport).poll_recv(&mut cx) {
            Poll::Ready(Some(Ok(datagram))) => conn.handle_datagram(datagram).ok()?,
            _ => return None,
        }
    }
    None
}

/// [`flush_out`] bounded by a handshake deadline: a peer that stops reading
/// cannot hold the join open past it. If the peer has gone and said why, that is the
/// error.
#[cfg(any(feature = "server", feature = "client"))]
pub(crate) async fn flush_out_by<T: Transport>(
    transport: &mut T,
    conn: &mut Connection,
    deadline: Instant,
    phase: HandshakePhase,
) -> Result<(), JolyneError> {
    let deadline = tokio::time::Instant::from_std(deadline);
    match tokio::time::timeout_at(deadline, flush_out(transport, conn)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(last_word(transport, conn).unwrap_or(error)),
        Err(_) => Err(ProtocolError::Timeout(phase).into()),
    }
}

/// How long closing may spend draining output to a peer that stopped
/// reading.
pub(crate) const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Seals pending packets, drains them and closes the transport, giving up
/// after [`CLOSE_TIMEOUT`].
pub(crate) async fn close<T: Transport>(
    transport: &mut T,
    conn: &mut Connection,
) -> Result<(), JolyneError> {
    let drain = async {
        conn.flush()?;
        flush_out(transport, conn).await?;
        poll_fn(|cx| Pin::new(&mut *transport).poll_close(cx))
            .await
            .map_err(transport_error)
    };
    tokio::time::timeout(CLOSE_TIMEOUT, drain)
        .await
        .unwrap_or(Err(ProtocolError::CloseTimeout.into()))
}

/// Best-effort synchronous drain for `Drop`: sends what the transport accepts
/// right now without waiting.
pub(crate) fn flush_now<T: Transport>(transport: &mut T, conn: &mut Connection) {
    if conn.flush().is_err() {
        return;
    }
    let waker = futures::task::noop_waker();
    let mut cx = Context::from_waker(&waker);
    while conn.has_transmits() {
        match Pin::new(&mut *transport).poll_send_ready(&mut cx) {
            Poll::Ready(Ok(())) => {
                let Some(transmit) = conn.poll_transmit() else {
                    break;
                };
                if Pin::new(&mut *transport).start_send(transmit).is_err() {
                    return;
                }
                conn.transmit_accepted();
            }
            _ => break,
        }
    }
    let _ = Pin::new(&mut *transport).poll_flush(&mut cx);
}

/// The next datagram. The transport ending, or the peer closing it normally
/// ([`Transport::is_peer_close`]), is [`JolyneError::ConnectionClosed`].
async fn recv_datagram<T: Transport>(transport: &mut T) -> Result<Datagram, JolyneError> {
    match poll_fn(|cx| Pin::new(&mut *transport).poll_recv(cx)).await {
        Some(Ok(datagram)) => Ok(datagram),
        Some(Err(error)) if T::is_peer_close(&error) => Err(JolyneError::ConnectionClosed),
        Some(Err(error)) => Err(transport_error(error)),
        None => Err(JolyneError::ConnectionClosed),
    }
}

/// Drives a handshake phase to completion.
#[cfg(any(feature = "server", feature = "client"))]
pub(crate) async fn drive<T: Transport, P: Phase>(
    transport: &mut T,
    mut phase: P,
) -> Result<P::Next, Failure<P>> {
    loop {
        phase = match phase.advance(now()) {
            Ok(Step::Next(next)) => return Ok(next),
            Ok(Step::Wait(phase)) => phase,
            Err(failure) => return Err(failure),
        };
        // Writes share the phase deadline: a peer that stops reading cannot
        // hold the join open past it.
        let deadline = phase.deadline();
        if let Err(error) = flush_out_by(transport, phase.connection(), deadline, P::PHASE).await {
            return Err(Failure::new(error, phase));
        }
        let wake = tokio::time::Instant::from_std(phase.poll_timeout());
        match tokio::time::timeout_at(wake, recv_datagram(transport)).await {
            Ok(Ok(datagram)) => {
                if let Err(error) = phase.handle_datagram(datagram) {
                    return Err(Failure::new(error, phase));
                }
            }
            Ok(Err(error)) => return Err(Failure::new(error, phase)),
            // Timer or deadline: `advance` handles both.
            Err(_) => {}
        }
    }
}

/// The next inbound packet in the play state, running the interval flush
/// timer while waiting.
///
/// Cancel-safe: pending output is drained before a packet is taken from the
/// queue, and nothing is awaited between taking it and returning it.
pub(crate) async fn recv_raw<T: Transport>(
    transport: &mut T,
    conn: &mut Connection,
) -> Result<RawPacket, JolyneError> {
    loop {
        // Fire a due interval flush even while packets keep arriving.
        if conn.poll_timeout().is_some() {
            conn.handle_timeout(now())?;
        }
        flush_out(transport, conn).await?;
        if let Some(packet) = conn.next_packet()? {
            return Ok(packet);
        }
        let datagram = match conn.poll_timeout() {
            Some(at) => {
                match tokio::time::timeout_at(
                    tokio::time::Instant::from_std(at),
                    recv_datagram(transport),
                )
                .await
                {
                    Ok(datagram) => datagram?,
                    Err(_) => {
                        conn.handle_timeout(now())?;
                        continue;
                    }
                }
            }
            None => recv_datagram(transport).await?,
        };
        conn.handle_datagram(datagram)?;
    }
}

/// Drains transmits produced by a queue operation (immediate mode, auto-seal
/// limits); this is where transport backpressure reaches the sender.
pub(crate) async fn after_send<T: Transport>(
    transport: &mut T,
    conn: &mut Connection,
) -> Result<(), JolyneError> {
    if conn.poll_timeout().is_some() {
        conn.handle_timeout(now())?;
    }
    if conn.has_transmits() {
        flush_out(transport, conn).await?;
    }
    Ok(())
}
