//! A scripted adapter for tests without hardware.

use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use crate::{Config, Delivery, Frame, Transport};

/// A scripted CEC adapter. Each [`MockTransport::expect`] queues one
/// frame the session must send next and what sending it returns; a
/// different frame panics.
///
/// ```
/// use cec_rs::{Config, Delivery, Frame, MockTransport, PowerStatus, Session};
///
/// let mock = MockTransport::new().expect(
///     Frame::give_device_power_status(0),
///     Ok(Delivery::replied(&[0x90, 0x00])),
/// );
/// let mut session = Session::new(mock, Config::new("Signage")).unwrap();
/// assert_eq!(session.power_status(0).unwrap(), Some(PowerStatus::On));
/// session.close().assert_done();
/// ```
#[derive(Debug)]
pub struct MockTransport {
    address: u8,
    physical_address: u16,
    claim_error: Option<io::ErrorKind>,
    claimed: Option<Config>,
    released: bool,
    script: VecDeque<(Frame, io::Result<Delivery>)>,
}

impl Default for MockTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl MockTransport {
    /// An adapter at physical address 1.0.0.0 that claims logical
    /// address 4 (playback 1) and expects nothing.
    #[must_use]
    pub fn new() -> Self {
        Self {
            address: 4,
            physical_address: 0x1000,
            claim_error: None,
            claimed: None,
            released: false,
            script: VecDeque::new(),
        }
    }

    /// Claim `address` instead of 4.
    #[must_use]
    pub fn claims(mut self, address: u8) -> Self {
        self.address = address;
        self
    }

    /// Fail the claim with `kind`.
    #[must_use]
    pub fn claim_fails(mut self, kind: io::ErrorKind) -> Self {
        self.claim_error = Some(kind);
        self
    }

    /// Report `physical_address` instead of 1.0.0.0.
    #[must_use]
    pub fn physical_address(mut self, physical_address: u16) -> Self {
        self.physical_address = physical_address;
        self
    }

    /// Expect `frame` next, and answer it with `result`.
    #[must_use]
    pub fn expect(mut self, frame: Frame, result: io::Result<Delivery>) -> Self {
        self.script.push_back((frame, result));
        self
    }

    /// The configuration the last claim used.
    #[must_use]
    pub fn claimed(&self) -> Option<&Config> {
        self.claimed.as_ref()
    }

    /// Whether the logical address was released.
    #[must_use]
    pub fn released(&self) -> bool {
        self.released
    }

    /// Panics unless every expected frame was sent.
    ///
    /// # Panics
    /// When frames are still expected.
    pub fn assert_done(&self) {
        assert!(
            self.script.is_empty(),
            "expected frames were not sent: {:?}",
            self.script
                .iter()
                .map(|(frame, _)| frame)
                .collect::<Vec<_>>()
        );
    }
}

impl Transport for MockTransport {
    fn claim(&mut self, config: &Config) -> io::Result<u8> {
        if let Some(kind) = self.claim_error {
            return Err(kind.into());
        }
        self.claimed = Some(config.clone());
        self.released = false;
        Ok(self.address)
    }

    fn transmit(
        &mut self,
        initiator: u8,
        frame: &Frame,
        _reply_timeout: Duration,
    ) -> io::Result<Delivery> {
        assert!(self.claimed.is_some(), "sent {frame:?} without a claim");
        assert_eq!(initiator, self.address, "sent from an unclaimed address");
        let (expected, result) = self
            .script
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected frame {frame:?}"));
        assert_eq!(*frame, expected, "unexpected frame");
        result
    }

    fn physical_address(&mut self) -> io::Result<u16> {
        Ok(self.physical_address)
    }

    fn release(&mut self) {
        self.released = true;
    }
}
