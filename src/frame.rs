//! CEC messages, opcodes, logical addresses and the results of sending them.

use std::io;

use crate::{PowerStatus, UiCommand};

/// CEC opcodes (HDMI 1.4b, CEC table 8 onwards) used by this crate and
/// commonly needed by callers. Any other opcode can be sent raw with
/// [`Frame::new`].
pub mod opcode {
    /// `<Feature Abort>`: the destination refused or did not support a message.
    pub const FEATURE_ABORT: u8 = 0x00;
    /// `<Image View On>`: wake the TV and show the sending source.
    pub const IMAGE_VIEW_ON: u8 = 0x04;
    /// `<Text View On>`: wake the TV and remove any menu.
    pub const TEXT_VIEW_ON: u8 = 0x0d;
    /// `<Standby>`: switch the destination (or every device) to standby.
    pub const STANDBY: u8 = 0x36;
    /// `<User Control Pressed>`, with one [`UiCommand`](crate::UiCommand) operand.
    pub const USER_CONTROL_PRESSED: u8 = 0x44;
    /// `<User Control Released>`.
    pub const USER_CONTROL_RELEASED: u8 = 0x45;
    /// `<Give OSD Name>`.
    pub const GIVE_OSD_NAME: u8 = 0x46;
    /// `<Set OSD Name>`: the name a TV shows for this source.
    pub const SET_OSD_NAME: u8 = 0x47;
    /// `<Routing Change>`.
    pub const ROUTING_CHANGE: u8 = 0x80;
    /// `<Active Source>`, broadcast with the sender's physical address.
    pub const ACTIVE_SOURCE: u8 = 0x82;
    /// `<Give Physical Address>`.
    pub const GIVE_PHYSICAL_ADDRESS: u8 = 0x83;
    /// `<Report Physical Address>`.
    pub const REPORT_PHYSICAL_ADDRESS: u8 = 0x84;
    /// `<Request Active Source>`.
    pub const REQUEST_ACTIVE_SOURCE: u8 = 0x85;
    /// `<Set Stream Path>`.
    pub const SET_STREAM_PATH: u8 = 0x86;
    /// `<Device Vendor ID>`.
    pub const DEVICE_VENDOR_ID: u8 = 0x87;
    /// `<Give Device Vendor ID>`.
    pub const GIVE_DEVICE_VENDOR_ID: u8 = 0x8c;
    /// `<Give Device Power Status>`; the reply is `<Report Power Status>`.
    pub const GIVE_DEVICE_POWER_STATUS: u8 = 0x8f;
    /// `<Report Power Status>`, with one power-status operand.
    pub const REPORT_POWER_STATUS: u8 = 0x90;
    /// `<Inactive Source>`.
    pub const INACTIVE_SOURCE: u8 = 0x9d;
    /// `<CEC Version>`.
    pub const CEC_VERSION: u8 = 0x9e;
    /// `<Get CEC Version>`.
    pub const GET_CEC_VERSION: u8 = 0x9f;
}

/// CEC logical addresses (HDMI 1.4b, CEC table 5).
pub mod address {
    /// The TV.
    pub const TV: u8 = 0x0;
    /// Recording device 1.
    pub const RECORDING_1: u8 = 0x1;
    /// Recording device 2.
    pub const RECORDING_2: u8 = 0x2;
    /// Tuner 1.
    pub const TUNER_1: u8 = 0x3;
    /// Playback device 1.
    pub const PLAYBACK_1: u8 = 0x4;
    /// The audio system (soundbar, AV receiver).
    pub const AUDIO_SYSTEM: u8 = 0x5;
    /// Playback device 2.
    pub const PLAYBACK_2: u8 = 0x8;
    /// Playback device 3.
    pub const PLAYBACK_3: u8 = 0xb;
    /// Every device. Broadcasts are not acknowledged.
    pub const BROADCAST: u8 = 0xf;
}

/// Operand bytes that fit in a CEC message after the header and the
/// opcode: a message is at most 16 bytes.
pub const MAX_OPERANDS: usize = 14;

/// One CEC message to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Logical address of the destination, 0-15 (15 is broadcast).
    pub destination: u8,
    /// The opcode.
    pub opcode: u8,
    /// At most [`MAX_OPERANDS`] bytes.
    pub operands: Vec<u8>,
    /// Opcode of the reply to wait for, or 0 for none.
    pub reply: u8,
}

impl Frame {
    /// A message that expects no reply.
    #[must_use]
    pub fn new(destination: u8, opcode: u8, operands: &[u8]) -> Self {
        Self {
            destination,
            opcode,
            operands: operands.to_vec(),
            reply: 0,
        }
    }

    /// The same message, waiting for a reply with opcode `reply`.
    #[must_use]
    pub fn expecting(self, reply: u8) -> Self {
        Self { reply, ..self }
    }

    /// `<Image View On>` to `to` (normally the TV).
    #[must_use]
    pub fn image_view_on(to: u8) -> Self {
        Self::new(to, opcode::IMAGE_VIEW_ON, &[])
    }

    /// `<Standby>` to `to`; [`address::BROADCAST`] puts every device in standby.
    #[must_use]
    pub fn standby(to: u8) -> Self {
        Self::new(to, opcode::STANDBY, &[])
    }

    /// `<Set OSD Name>` to `to`.
    #[must_use]
    pub fn set_osd_name(to: u8, name: &[u8]) -> Self {
        Self::new(to, opcode::SET_OSD_NAME, name)
    }

    /// Broadcast `<Active Source>` for `physical_address` (e.g. `0x1000`
    /// for 1.0.0.0).
    #[must_use]
    pub fn active_source(physical_address: u16) -> Self {
        Self::new(
            address::BROADCAST,
            opcode::ACTIVE_SOURCE,
            &physical_address.to_be_bytes(),
        )
    }

    /// `<Give Device Power Status>` to `to`, waiting for `<Report Power Status>`.
    #[must_use]
    pub fn give_device_power_status(to: u8) -> Self {
        Self::new(to, opcode::GIVE_DEVICE_POWER_STATUS, &[]).expecting(opcode::REPORT_POWER_STATUS)
    }

    /// `<User Control Pressed>` with `key` to `to`.
    #[must_use]
    pub fn user_control_pressed(to: u8, key: UiCommand) -> Self {
        Self::new(to, opcode::USER_CONTROL_PRESSED, &[key.code()])
    }

    /// `<User Control Released>` to `to`.
    #[must_use]
    pub fn user_control_released(to: u8) -> Self {
        Self::new(to, opcode::USER_CONTROL_RELEASED, &[])
    }

    /// Checks the frame fits a CEC message.
    ///
    /// # Errors
    /// `InvalidInput` for more than [`MAX_OPERANDS`] operands or a
    /// destination above 15.
    pub fn validate(&self) -> io::Result<()> {
        if self.operands.len() > MAX_OPERANDS || self.destination > 0xf {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "CEC frame does not fit a message",
            ));
        }
        Ok(())
    }
}

/// Ready-made message sequences, each meant to be sent under one
/// logical-address claim with [`Session::transmit`](crate::Session::transmit).
pub mod sequence {
    use super::{Frame, address};
    use crate::UiCommand;

    /// Wake the TV with `<Image View On>`, then name this source with
    /// `<Set OSD Name>` when `osd_name` is not empty.
    ///
    /// The kernel answers a TV's `<Give OSD Name>` itself, but only
    /// while the logical address is claimed. A short-lived claim misses
    /// a TV that asks later, so the name is sent unprompted.
    #[must_use]
    pub fn power_on(osd_name: &[u8]) -> Vec<Frame> {
        let mut frames = vec![Frame::image_view_on(address::TV)];
        if !osd_name.is_empty() {
            frames.push(Frame::set_osd_name(address::TV, osd_name));
        }
        frames
    }

    /// One Touch Play: wake the TV, broadcast `<Active Source>` with
    /// `physical_address` so the TV switches to this input, then name it
    /// (when `osd_name` is not empty).
    #[must_use]
    pub fn one_touch_play(physical_address: u16, osd_name: &[u8]) -> Vec<Frame> {
        let mut frames = vec![
            Frame::image_view_on(address::TV),
            Frame::active_source(physical_address),
        ];
        if !osd_name.is_empty() {
            frames.push(Frame::set_osd_name(address::TV, osd_name));
        }
        frames
    }

    /// Press and release `key` at `to`.
    #[must_use]
    pub fn key_press(to: u8, key: UiCommand) -> Vec<Frame> {
        vec![
            Frame::user_control_pressed(to, key),
            Frame::user_control_released(to),
        ]
    }
}

/// `tx_status` bits from `linux/cec.h`.
pub mod tx_status {
    /// The message was sent and, unless broadcast, acknowledged.
    pub const OK: u8 = 0x01;
    /// Arbitration was lost.
    pub const ARB_LOST: u8 = 0x02;
    /// The destination did not acknowledge.
    pub const NACK: u8 = 0x04;
    /// A low drive was detected on the bus.
    pub const LOW_DRIVE: u8 = 0x08;
    /// Some other error.
    pub const ERROR: u8 = 0x10;
    /// The kernel gave up after its retries.
    pub const MAX_RETRIES: u8 = 0x20;
    /// The transmit was aborted.
    pub const ABORTED: u8 = 0x40;
    /// The adapter did not report the transmit's outcome in time.
    pub const TIMEOUT: u8 = 0x80;
}

/// `rx_status` bits from `linux/cec.h`.
pub mod rx_status {
    /// The awaited reply arrived.
    pub const OK: u8 = 0x01;
    /// No reply arrived in time.
    pub const TIMEOUT: u8 = 0x02;
    /// The reply was `<Feature Abort>` for the request.
    pub const FEATURE_ABORT: u8 = 0x04;
    /// Waiting for the reply was aborted.
    pub const ABORTED: u8 = 0x08;
}

/// How a transmitted message fared on the bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Acknowledged by the destination. For a broadcast: sent, and no
    /// device rejected it.
    Acknowledged,
    /// Sent, but nobody acknowledged it: there is no device at the
    /// destination address, or it is asleep.
    NotAcknowledged,
    /// Not delivered for another reason (arbitration, low drive,
    /// aborted, adapter timeout).
    Failed,
}

/// The result of one transmitted [`Frame`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    tx_status: u8,
    rx_status: u8,
    reply: Vec<u8>,
}

impl Delivery {
    /// A result with the kernel's raw status bytes and the reply
    /// (opcode and operands, without the header). For transports and
    /// mocks.
    #[must_use]
    pub fn new(tx_status: u8, rx_status: u8, reply: &[u8]) -> Self {
        Self {
            tx_status,
            rx_status,
            reply: reply.to_vec(),
        }
    }

    /// An acknowledged message with no reply.
    #[must_use]
    pub fn acknowledged() -> Self {
        Self::new(tx_status::OK, 0, &[])
    }

    /// A message nobody acknowledged.
    #[must_use]
    pub fn not_acknowledged() -> Self {
        Self::new(tx_status::NACK | tx_status::MAX_RETRIES, 0, &[])
    }

    /// An acknowledged message answered with `reply` (opcode first).
    #[must_use]
    pub fn replied(reply: &[u8]) -> Self {
        Self::new(tx_status::OK, rx_status::OK, reply)
    }

    /// Whether the destination acknowledged the message.
    #[must_use]
    pub fn is_acknowledged(&self) -> bool {
        self.tx_status & tx_status::OK != 0
    }

    /// The outcome on the bus.
    #[must_use]
    pub fn outcome(&self) -> Outcome {
        if self.is_acknowledged() {
            Outcome::Acknowledged
        } else if self.tx_status & tx_status::NACK != 0 {
            Outcome::NotAcknowledged
        } else {
            Outcome::Failed
        }
    }

    /// The kernel's `tx_status` bits (see [`tx_status`](mod@tx_status)).
    #[must_use]
    pub fn tx_status(&self) -> u8 {
        self.tx_status
    }

    /// The kernel's `rx_status` bits (see [`rx_status`](mod@rx_status)).
    #[must_use]
    pub fn rx_status(&self) -> u8 {
        self.rx_status
    }

    /// The reply (opcode, then operands) when one was awaited and arrived.
    #[must_use]
    pub fn reply(&self) -> Option<&[u8]> {
        (self.is_acknowledged() && self.rx_status & rx_status::OK != 0 && !self.reply.is_empty())
            .then_some(self.reply.as_slice())
    }

    /// Whether the destination answered the request with `<Feature Abort>`.
    #[must_use]
    pub fn is_feature_abort(&self) -> bool {
        self.rx_status & rx_status::FEATURE_ABORT != 0
    }

    /// The power status in a `<Report Power Status>` reply, if that is
    /// what arrived.
    #[must_use]
    pub fn power_status(&self) -> Option<PowerStatus> {
        match self.reply()? {
            [opcode::REPORT_POWER_STATUS, status, ..] if !self.is_feature_abort() => {
                Some(PowerStatus::from_code(*status))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequences_match_the_cec_procedures() {
        assert_eq!(
            sequence::power_on(b"Anthias"),
            [Frame::new(0, 0x04, &[]), Frame::new(0, 0x47, b"Anthias")]
        );
        assert_eq!(sequence::power_on(b""), [Frame::new(0, 0x04, &[])]);
        assert_eq!(
            sequence::one_touch_play(0x2100, b"Anthias"),
            [
                Frame::new(0, 0x04, &[]),
                Frame::new(0xf, 0x82, &[0x21, 0x00]),
                Frame::new(0, 0x47, b"Anthias"),
            ]
        );
        assert_eq!(
            sequence::key_press(5, UiCommand::VolumeDown),
            [Frame::new(5, 0x44, &[0x42]), Frame::new(5, 0x45, &[])]
        );
        assert_eq!(
            sequence::key_press(0, UiCommand::PowerOnFunction),
            [Frame::new(0, 0x44, &[0x6d]), Frame::new(0, 0x45, &[])]
        );
        assert_eq!(Frame::give_device_power_status(0).reply, 0x90);
    }

    #[test]
    fn decodes_power_replies() {
        for (code, status) in [
            (0, PowerStatus::On),
            (1, PowerStatus::Standby),
            (2, PowerStatus::TransitionToOn),
            (3, PowerStatus::TransitionToStandby),
            (4, PowerStatus::Other(4)),
        ] {
            assert_eq!(
                Delivery::replied(&[0x90, code]).power_status(),
                Some(status)
            );
        }
        // Acknowledged, but no reply in time.
        let silent = Delivery::new(tx_status::OK, rx_status::TIMEOUT, &[]);
        assert_eq!(silent.power_status(), None);
        assert_eq!(silent.outcome(), Outcome::Acknowledged);
        // A reply without its operand.
        assert_eq!(Delivery::replied(&[0x90]).power_status(), None);
        // `<Feature Abort>` for the request.
        let abort = Delivery::new(
            tx_status::OK,
            rx_status::OK | rx_status::FEATURE_ABORT,
            &[0x00, 0x8f, 0x04],
        );
        assert!(abort.is_feature_abort());
        assert_eq!(abort.power_status(), None);
        // Nobody there: the reply buffer is not trusted.
        let nak = Delivery::new(tx_status::NACK, rx_status::OK, &[0x90, 0]);
        assert_eq!(nak.outcome(), Outcome::NotAcknowledged);
        assert_eq!(nak.power_status(), None);
        assert_eq!(
            Delivery::new(tx_status::ARB_LOST, 0, &[]).outcome(),
            Outcome::Failed
        );
    }

    #[test]
    fn rejects_frames_that_do_not_fit() {
        for bad in [Frame::new(0, 0x47, &[b'x'; 15]), Frame::new(16, 0x04, &[])] {
            assert_eq!(
                bad.validate().unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
        assert!(Frame::new(0, 0x47, &[b'x'; 14]).validate().is_ok());
    }
}
