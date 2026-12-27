//! A logical-address claim on one adapter, and what can be sent under it.

use std::io;
use std::time::Duration;

use crate::{Config, Delivery, Frame, PowerStatus, UiCommand, address, sequence};

/// Where a [`Session`] sends its frames: the kernel adapter
/// ([`KernelTransport`](crate::KernelTransport)), or
/// [`MockTransport`](crate::MockTransport) in tests.
pub trait Transport {
    /// Claims one logical address as `config` describes and returns it.
    /// Clears any address an earlier process left configured first.
    ///
    /// # Errors
    /// `TimedOut` when no address was claimed within
    /// `config.claim_timeout`, or the transport's own error.
    fn claim(&mut self, config: &Config) -> io::Result<u8>;

    /// Sends `frame` from `initiator` and waits for its outcome, and for
    /// its reply (up to `reply_timeout`) when `frame.reply` is set.
    ///
    /// # Errors
    /// The transport's error; a NAK is a [`Delivery`], not an error.
    fn transmit(
        &mut self,
        initiator: u8,
        frame: &Frame,
        reply_timeout: Duration,
    ) -> io::Result<Delivery>;

    /// This adapter's physical address (`0x1000` is 1.0.0.0, `0xffff`
    /// is no link).
    ///
    /// # Errors
    /// The transport's error.
    fn physical_address(&mut self) -> io::Result<u16>;

    /// Gives the logical address back. Best effort.
    fn release(&mut self);
}

/// A claimed logical address on one adapter. Dropping it releases the
/// address.
///
/// Every method sends synchronously and returns once the kernel has
/// the outcome. Calls do not time out on their own if the driver
/// wedges; run them under [`with_timeout`](crate::with_timeout) for a
/// hard bound.
#[derive(Debug)]
pub struct Session<T: Transport> {
    transport: Option<T>,
    config: Config,
    address: u8,
}

impl<T: Transport> Session<T> {
    /// Claims a logical address on `transport`.
    ///
    /// # Errors
    /// `InvalidInput` for a bad [`Config`], otherwise as [`Transport::claim`].
    pub fn new(mut transport: T, config: Config) -> io::Result<Self> {
        config.validate()?;
        let address = transport.claim(&config)?;
        Ok(Self {
            transport: Some(transport),
            config,
            address,
        })
    }

    /// The claimed logical address.
    #[must_use]
    pub fn logical_address(&self) -> u8 {
        self.address
    }

    /// The configuration the address was claimed with.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Releases the address and returns the transport.
    ///
    /// # Panics
    /// Never: the transport is only taken out here, by value.
    #[must_use]
    pub fn close(mut self) -> T {
        let mut transport = self
            .transport
            .take()
            .expect("transport present until close");
        transport.release();
        transport
    }

    fn transport(&mut self) -> &mut T {
        self.transport
            .as_mut()
            .expect("transport present until close")
    }

    /// Sends one frame.
    ///
    /// # Errors
    /// `InvalidInput` when the frame does not fit a message, otherwise
    /// as [`Transport::transmit`].
    pub fn send(&mut self, frame: &Frame) -> io::Result<Delivery> {
        frame.validate()?;
        let (initiator, timeout) = (self.address, self.config.reply_timeout);
        self.transport().transmit(initiator, frame, timeout)
    }

    /// Sends `frames` in order and returns one [`Delivery`] per frame
    /// sent.
    ///
    /// Stops at the first frame that cannot be sent (a NAK does not
    /// stop it). That error is returned when nothing was sent yet, and
    /// always when it is `TimedOut`: a stalled transmit fails the whole
    /// sequence rather than looking like a refused frame. Any other
    /// later error keeps the results of the frames already sent.
    ///
    /// # Errors
    /// As described above.
    pub fn transmit(&mut self, frames: &[Frame]) -> io::Result<Vec<Delivery>> {
        let mut sent = Vec::with_capacity(frames.len());
        for frame in frames {
            match self.send(frame) {
                Ok(delivery) => sent.push(delivery),
                Err(err) if sent.is_empty() || err.kind() == io::ErrorKind::TimedOut => {
                    return Err(err);
                }
                Err(_) => break,
            }
        }
        Ok(sent)
    }

    /// Asks `to` for its power status. `None` when it did not answer:
    /// no NAK-free reply arrived, or it sent `<Feature Abort>`.
    ///
    /// # Errors
    /// As [`Session::send`].
    pub fn power_status(&mut self, to: u8) -> io::Result<Option<PowerStatus>> {
        Ok(self
            .send(&Frame::give_device_power_status(to))?
            .power_status())
    }

    /// Wakes the TV with `<Image View On>` and names this source (see
    /// [`sequence::power_on`]). The first delivery is the one that
    /// counts; the name is best effort.
    ///
    /// # Errors
    /// As [`Session::transmit`].
    pub fn power_on(&mut self) -> io::Result<Vec<Delivery>> {
        let frames = sequence::power_on(self.config.osd_name.as_bytes());
        self.transmit(&frames)
    }

    /// Puts `to` in standby (the TV is [`address::TV`]).
    ///
    /// # Errors
    /// As [`Session::send`].
    pub fn standby(&mut self, to: u8) -> io::Result<Delivery> {
        self.send(&Frame::standby(to))
    }

    /// One Touch Play (see [`sequence::one_touch_play`]): wakes the TV
    /// and switches it to this adapter's input. It succeeded when the
    /// first two deliveries are acknowledged.
    ///
    /// # Errors
    /// As [`Session::transmit`], or reading the physical address failed.
    pub fn one_touch_play(&mut self) -> io::Result<Vec<Delivery>> {
        let physical_address = self.transport().physical_address()?;
        let frames = sequence::one_touch_play(physical_address, self.config.osd_name.as_bytes());
        self.transmit(&frames)
    }

    /// Presses and releases `key` at `to`. The press is the delivery
    /// that counts.
    ///
    /// # Errors
    /// As [`Session::transmit`].
    pub fn press(&mut self, to: u8, key: UiCommand) -> io::Result<Vec<Delivery>> {
        self.transmit(&sequence::key_press(to, key))
    }

    /// Switches the TV on with the Power On Function key (`0x6d`), for
    /// TVs that ignore `<Image View On>`.
    ///
    /// # Errors
    /// As [`Session::transmit`].
    pub fn power_on_function(&mut self) -> io::Result<Vec<Delivery>> {
        self.press(address::TV, UiCommand::PowerOnFunction)
    }

    /// Switches the TV off with the Power Off Function key (`0x6c`), for
    /// TVs that ignore `<Standby>`.
    ///
    /// # Errors
    /// As [`Session::transmit`].
    pub fn power_off_function(&mut self) -> io::Result<Vec<Delivery>> {
        self.press(address::TV, UiCommand::PowerOffFunction)
    }
}

impl<T: Transport> Drop for Session<T> {
    fn drop(&mut self) {
        if let Some(transport) = self.transport.as_mut() {
            transport.release();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockTransport;

    fn frame(destination: u8, opcode: u8, operands: &[u8]) -> Frame {
        Frame::new(destination, opcode, operands)
    }

    #[test]
    fn a_later_failure_keeps_what_was_sent() {
        let mock = MockTransport::new()
            .claims(4)
            .expect(frame(0, 0x04, &[]), Ok(Delivery::acknowledged()))
            .expect(frame(0, 0x47, b"Anthias"), Err(io::ErrorKind::Other.into()));
        let mut session = Session::new(mock, Config::new("Anthias")).unwrap();
        let sent = session
            .transmit(&[
                frame(0, 0x04, &[]),
                frame(0, 0x47, b"Anthias"),
                frame(0, 0x36, &[]),
            ])
            .unwrap();
        assert_eq!(sent.len(), 1, "frames after a failure are not sent");
        assert!(sent[0].is_acknowledged());
        session.close().assert_done();

        let mock =
            MockTransport::new().expect(frame(0, 0x04, &[]), Err(io::ErrorKind::TimedOut.into()));
        let mut session = Session::new(mock, Config::new("")).unwrap();
        let err = session.transmit(&[frame(0, 0x04, &[])]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn a_later_timeout_fails_the_whole_command() {
        // An acknowledged key press whose release timed out must not be
        // reported as delivered.
        let mock = MockTransport::new()
            .expect(frame(5, 0x44, &[0x41]), Ok(Delivery::acknowledged()))
            .expect(frame(5, 0x45, &[]), Err(io::ErrorKind::TimedOut.into()));
        let mut session = Session::new(mock, Config::new("")).unwrap();
        let err = session.press(5, UiCommand::VolumeUp).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        session.close().assert_done();
    }

    #[test]
    fn an_oversized_later_frame_keeps_what_was_sent() {
        let mock = MockTransport::new().expect(frame(0, 0x04, &[]), Ok(Delivery::acknowledged()));
        let mut session = Session::new(mock, Config::new("")).unwrap();
        let sent = session
            .transmit(&[frame(0, 0x04, &[]), frame(0, 0x47, &[b'x'; 15])])
            .unwrap();
        assert_eq!(sent.len(), 1);
        let err = session.send(&frame(16, 0x04, &[])).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        session.close().assert_done();
    }

    #[test]
    fn a_nak_does_not_stop_a_sequence() {
        let mock = MockTransport::new()
            .claims(8)
            .expect(frame(0, 0x04, &[]), Ok(Delivery::not_acknowledged()))
            .expect(frame(0, 0x47, b"Octo"), Ok(Delivery::acknowledged()));
        let mut session = Session::new(mock, Config::new("Octo")).unwrap();
        assert_eq!(session.logical_address(), 8);
        let sent = session.power_on().unwrap();
        assert_eq!(
            sent.iter()
                .map(Delivery::is_acknowledged)
                .collect::<Vec<_>>(),
            [false, true]
        );
        session.close().assert_done();
    }

    #[test]
    fn high_level_commands_send_the_right_frames() {
        let mock = MockTransport::new()
            .physical_address(0x2100)
            .expect(
                frame(0, 0x8f, &[]).expecting(0x90),
                Ok(Delivery::replied(&[0x90, 0x01])),
            )
            .expect(frame(0, 0x36, &[]), Ok(Delivery::acknowledged()))
            .expect(frame(0, 0x04, &[]), Ok(Delivery::acknowledged()))
            .expect(
                frame(0xf, 0x82, &[0x21, 0x00]),
                Ok(Delivery::acknowledged()),
            )
            .expect(frame(0, 0x47, b"Anthias"), Ok(Delivery::acknowledged()))
            .expect(frame(0, 0x44, &[0x6d]), Ok(Delivery::acknowledged()))
            .expect(frame(0, 0x45, &[]), Ok(Delivery::acknowledged()))
            .expect(frame(0, 0x44, &[0x6c]), Ok(Delivery::acknowledged()))
            .expect(frame(0, 0x45, &[]), Ok(Delivery::acknowledged()))
            .expect(
                frame(0, 0x8f, &[]).expecting(0x90),
                Ok(Delivery::not_acknowledged()),
            );
        let mut session = Session::new(mock, Config::new("Anthias")).unwrap();
        assert_eq!(session.power_status(0).unwrap(), Some(PowerStatus::Standby));
        assert!(session.standby(0).unwrap().is_acknowledged());
        assert_eq!(session.one_touch_play().unwrap().len(), 3);
        assert_eq!(session.power_on_function().unwrap().len(), 2);
        assert_eq!(session.power_off_function().unwrap().len(), 2);
        assert_eq!(session.power_status(0).unwrap(), None);
        let mock = session.close();
        assert!(mock.released());
        mock.assert_done();
    }

    #[test]
    fn a_bad_name_claims_nothing() {
        let err = Session::new(MockTransport::new(), Config::new("x".repeat(15))).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_failed_claim_is_an_error() {
        let mock = MockTransport::new().claim_fails(io::ErrorKind::TimedOut);
        let err = Session::new(mock, Config::new("")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }
}
