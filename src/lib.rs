//! Synchronous HDMI-CEC control over the Linux kernel CEC interface
//! (`/dev/cecN`, `linux/cec.h`): power status, power on and standby,
//! One Touch Play and remote-control keys, with no libcec and no
//! `cec-ctl`.
//!
//! ```no_run
//! use cec_rs::{Config, address};
//!
//! # fn main() -> std::io::Result<()> {
//! // The adapter wired to HDMI-A-1, through the kernel's connector mapping.
//! let adapter = cec_rs::Adapter::for_output("HDMI-A-1")
//!     .or_else(|| cec_rs::adapters().into_iter().find(|a| a.has_link()))
//!     .expect("no CEC adapter with a display");
//! let mut session = adapter.open(Config::new("Signage"))?;
//! println!("TV is {:?}", session.power_status(address::TV)?);
//! session.power_on()?;
//! # Ok(())
//! # }
//! ```
//!
//! Errors are [`std::io::Error`], so the kernel's errno is kept. The kinds
//! this crate produces itself: `Unsupported` off Linux, `InvalidInput` for a
//! frame or OSD name that does not fit a message, and `TimedOut` when no
//! logical address could be claimed or (under [`with_timeout`]) a call
//! stalled. A message nobody acknowledged is not an error: check
//! [`Delivery::outcome`].

mod adapter;
mod frame;
#[cfg(target_os = "linux")]
mod linux;
mod mock;
mod session;
mod types;

use std::io;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

pub use adapter::{Adapter, CAP_TRANSMIT, PROBE_TIMEOUT, adapters, adapters_within};
pub use frame::{
    Delivery, Frame, MAX_OPERANDS, Outcome, address, opcode, rx_status, sequence, tx_status,
};
#[cfg(target_os = "linux")]
pub use linux::KernelTransport;
pub use mock::MockTransport;
pub use session::{Session, Transport};
pub use types::{Config, DeviceType, PowerStatus, UiCommand};

/// Runs `op` on a worker thread and waits at most `timeout` for it.
///
/// An ioctl on a wedged CEC driver can block for a long time. On timeout
/// this returns `TimedOut` while the worker carries on; `hold` moves into
/// the worker and is dropped only once `op` has really returned. Pass a
/// lock guard (or an `Arc` of one) there to keep the adapter reserved
/// until the stuck call is over.
///
/// # Errors
/// `op`'s error, `TimedOut` when it took longer than `timeout`, or the
/// error spawning the thread.
pub fn with_timeout<T, G>(
    timeout: Duration,
    hold: G,
    op: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T>
where
    T: Send + 'static,
    G: Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("cec-ioctl".into())
        .spawn(move || {
            let result = op();
            drop(hold);
            let _ = tx.send(result);
        })?;
    match rx.recv_timeout(timeout) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "CEC operation exceeded its timeout",
        )),
        Err(err) => Err(io::Error::other(err)),
    }
}

/// Off Linux there is no kernel CEC interface: every call is
/// `Unsupported`, so code using this crate still builds everywhere.
#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub struct KernelTransport(());

#[cfg(not(target_os = "linux"))]
impl KernelTransport {
    /// Always `Unsupported` off Linux.
    ///
    /// # Errors
    /// Always.
    pub fn open(node: impl AsRef<std::path::Path>) -> io::Result<Self> {
        let _ = node;
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(not(target_os = "linux"))]
impl Transport for KernelTransport {
    fn claim(&mut self, _config: &Config) -> io::Result<u8> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn transmit(&mut self, _: u8, _: &Frame, _: Duration) -> io::Result<Delivery> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn physical_address(&mut self) -> io::Result<u16> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn release(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn bounds_calls_and_preserves_errors() {
        // The held value stays with the stuck worker until it returns.
        let held = Arc::new(Mutex::new(()));
        let (release, block) = mpsc::channel::<()>();
        let error = with_timeout(Duration::from_millis(20), Arc::clone(&held), move || {
            let _ = block.recv();
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert_eq!(Arc::strong_count(&held), 2, "the worker still holds it");
        let _ = release.send(());
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while Arc::strong_count(&held) > 1 {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }

        let error = with_timeout(Duration::from_secs(1), (), || {
            Err::<(), _>(io::ErrorKind::PermissionDenied.into())
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            with_timeout(Duration::from_secs(1), (), || Ok(7)).unwrap(),
            7
        );
    }

    #[test]
    fn a_missing_node_is_an_error() {
        let err = KernelTransport::open("/nonexistent/cec9").unwrap_err();
        #[cfg(target_os = "linux")]
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        #[cfg(not(target_os = "linux"))]
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
    }
}

/// The README's examples, compiled and run as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
