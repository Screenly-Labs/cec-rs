//! Power status, remote keys, device types and session configuration.

use std::fmt;
use std::io;
use std::time::Duration;

use crate::MAX_OPERANDS;

/// The `[Power Status]` operand of `<Report Power Status>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerStatus {
    /// On.
    On,
    /// In standby.
    Standby,
    /// Switching from standby to on.
    TransitionToOn,
    /// Switching from on to standby.
    TransitionToStandby,
    /// A value CEC 1.4 does not define.
    Other(u8),
}

impl PowerStatus {
    /// Decodes the operand byte.
    #[must_use]
    pub fn from_code(code: u8) -> Self {
        match code {
            0 => Self::On,
            1 => Self::Standby,
            2 => Self::TransitionToOn,
            3 => Self::TransitionToStandby,
            other => Self::Other(other),
        }
    }

    /// The name `cec-ctl` uses for it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Standby => "standby",
            Self::TransitionToOn => "to-on",
            Self::TransitionToStandby => "to-standby",
            Self::Other(_) => "unknown",
        }
    }
}

impl fmt::Display for PowerStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

macro_rules! ui_commands {
    ($($(#[$doc:meta])* $variant:ident = $code:literal, $name:literal;)*) => {
        /// A `[UI Command]` sent with `<User Control Pressed>` (HDMI 1.4b,
        /// CEC table 27). Any other code is [`UiCommand::Other`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum UiCommand {
            $($(#[$doc])* $variant,)*
            /// Any other UI command code.
            Other(u8),
        }

        impl UiCommand {
            /// Every named command, in code order.
            pub const ALL: &[UiCommand] = &[$(Self::$variant,)*];

            /// The UI command code.
            #[must_use]
            pub fn code(self) -> u8 {
                match self {
                    $(Self::$variant => $code,)*
                    Self::Other(code) => code,
                }
            }

            /// The command for `code`.
            #[must_use]
            pub fn from_code(code: u8) -> Self {
                match code {
                    $($code => Self::$variant,)*
                    other => Self::Other(other),
                }
            }

            /// The `snake_case` name (`volume_up`), or `None` for
            /// [`UiCommand::Other`].
            #[must_use]
            pub fn name(self) -> Option<&'static str> {
                match self {
                    $(Self::$variant => Some($name),)*
                    Self::Other(_) => None,
                }
            }

            /// Parses a name from [`UiCommand::name`], or a code such as `0x6d`.
            #[must_use]
            pub fn parse(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$variant),)*
                    other => {
                        let hex = other.strip_prefix("0x").or_else(|| other.strip_prefix("0X"))?;
                        u8::from_str_radix(hex, 16).ok().map(Self::from_code)
                    }
                }
            }
        }
    };
}

ui_commands! {
    /// Select / OK.
    Select = 0x00, "select";
    /// Up.
    Up = 0x01, "up";
    /// Down.
    Down = 0x02, "down";
    /// Left.
    Left = 0x03, "left";
    /// Right.
    Right = 0x04, "right";
    /// Root menu.
    RootMenu = 0x09, "root_menu";
    /// Setup menu.
    SetupMenu = 0x0a, "setup_menu";
    /// Contents menu.
    ContentsMenu = 0x0b, "contents_menu";
    /// Exit / back.
    Exit = 0x0d, "exit";
    /// Digit 0.
    Number0 = 0x20, "0";
    /// Digit 1.
    Number1 = 0x21, "1";
    /// Digit 2.
    Number2 = 0x22, "2";
    /// Digit 3.
    Number3 = 0x23, "3";
    /// Digit 4.
    Number4 = 0x24, "4";
    /// Digit 5.
    Number5 = 0x25, "5";
    /// Digit 6.
    Number6 = 0x26, "6";
    /// Digit 7.
    Number7 = 0x27, "7";
    /// Digit 8.
    Number8 = 0x28, "8";
    /// Digit 9.
    Number9 = 0x29, "9";
    /// Channel up. Steps the TV's own tuner; most TVs ignore it on an
    /// HDMI input.
    ChannelUp = 0x30, "channel_up";
    /// Channel down.
    ChannelDown = 0x31, "channel_down";
    /// Previous channel.
    PreviousChannel = 0x32, "previous_channel";
    /// Input select (cycles the TV's inputs).
    InputSelect = 0x34, "input_select";
    /// Display information.
    DisplayInformation = 0x35, "display_information";
    /// Power (a toggle on most TVs).
    Power = 0x40, "power";
    /// Volume up.
    VolumeUp = 0x41, "volume_up";
    /// Volume down.
    VolumeDown = 0x42, "volume_down";
    /// Mute (a toggle: CEC 1.4 has no separate keys TVs honour reliably).
    Mute = 0x43, "mute";
    /// Play.
    Play = 0x44, "play";
    /// Stop.
    Stop = 0x45, "stop";
    /// Pause.
    Pause = 0x46, "pause";
    /// Rewind.
    Rewind = 0x48, "rewind";
    /// Fast forward.
    FastForward = 0x49, "fast_forward";
    /// Mute function (mute, not toggle).
    MuteFunction = 0x65, "mute_function";
    /// Restore volume function (unmute).
    RestoreVolumeFunction = 0x66, "restore_volume_function";
    /// Power toggle function.
    PowerToggleFunction = 0x6b, "power_toggle_function";
    /// Power off function: switches the TV off. Some TVs honour this
    /// but ignore `<Standby>`.
    PowerOffFunction = 0x6c, "power_off_function";
    /// Power on function: switches the TV on. Some TVs honour this but
    /// ignore `<Image View On>`.
    PowerOnFunction = 0x6d, "power_on_function";
}

impl fmt::Display for UiCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(name) => f.write_str(name),
            None => write!(f, "{:#04x}", self.code()),
        }
    }
}

/// The kind of device a [`Session`](crate::Session) claims a logical
/// address as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeviceType {
    /// A playback device (logical address 4, 8 or 11): a media player.
    /// The default. Unlike an audio system, a TV does not hand it its
    /// speakers.
    #[default]
    Playback,
    /// A recording device (1, 2 or 9).
    Recording,
    /// A tuner (3, 6, 7 or 10).
    Tuner,
}

impl DeviceType {
    /// `(primary_device_type, log_addr_type, all_device_types)` for
    /// `struct cec_log_addrs`: three fields, three different enums.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn kernel_codes(self) -> (u8, u8, u8) {
        match self {
            Self::Playback => (4, 3, 0x10),
            Self::Recording => (1, 1, 0x40),
            Self::Tuner => (3, 2, 0x20),
        }
    }
}

/// How a [`Session`](crate::Session) presents itself on the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The name the TV shows for this source: printable ASCII, at most
    /// 14 bytes. Empty for none.
    pub osd_name: String,
    /// The device type to claim a logical address as.
    pub device_type: DeviceType,
    /// How long claiming a logical address may take.
    pub claim_timeout: Duration,
    /// How long to wait for a reply to a frame that expects one.
    pub reply_timeout: Duration,
}

impl Config {
    /// A playback device named `osd_name`, with a 2 s claim timeout and
    /// a 1 s reply timeout.
    #[must_use]
    pub fn new(osd_name: impl Into<String>) -> Self {
        Self {
            osd_name: osd_name.into(),
            device_type: DeviceType::Playback,
            claim_timeout: Duration::from_secs(2),
            reply_timeout: Duration::from_secs(1),
        }
    }

    /// Checks the OSD name.
    ///
    /// # Errors
    /// `InvalidInput` when it is longer than 14 bytes or not printable ASCII.
    pub fn validate(&self) -> io::Result<()> {
        let name = self.osd_name.as_bytes();
        if name.len() > MAX_OPERANDS || !name.iter().all(|b| (0x20..0x7f).contains(b)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "CEC OSD name must be at most 14 printable ASCII characters",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_commands_round_trip() {
        for key in UiCommand::ALL {
            assert_eq!(UiCommand::from_code(key.code()), *key);
            assert_eq!(UiCommand::parse(key.name().unwrap()), Some(*key));
        }
        for (name, code) in [
            ("volume_up", 0x41),
            ("volume_down", 0x42),
            ("mute", 0x43),
            ("channel_up", 0x30),
            ("channel_down", 0x31),
            ("power_off_function", 0x6c),
            ("power_on_function", 0x6d),
            ("0x6D", 0x6d),
            ("0x7f", 0x7f),
        ] {
            assert_eq!(UiCommand::parse(name).map(UiCommand::code), Some(code));
        }
        assert_eq!(UiCommand::parse("sideways"), None);
        assert_eq!(UiCommand::parse("0x100"), None);
        assert_eq!(UiCommand::Other(0x7f).to_string(), "0x7f");
        assert_eq!(UiCommand::PowerOnFunction.to_string(), "power_on_function");
    }

    #[test]
    fn osd_names_must_fit_a_message() {
        assert!(Config::new("Anthias").validate().is_ok());
        assert!(Config::new("").validate().is_ok());
        assert!(Config::new("x".repeat(14)).validate().is_ok());
        for bad in ["x".repeat(15), "Anthías".into(), "a\nb".into()] {
            assert_eq!(
                Config::new(bad).validate().unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }
}
