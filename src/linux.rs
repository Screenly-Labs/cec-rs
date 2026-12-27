//! The Linux kernel CEC interface: ioctl layouts from `linux/cec.h`.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rustix::ioctl::{self, Opcode, Updater};

use crate::{Adapter, Config, Delivery, Frame, Transport, rx_status};

const CAPS: Opcode = ioctl::opcode::read_write::<[u8; 76]>(b'a', 0);
const PHYSICAL_ADDRESS: Opcode = ioctl::opcode::read::<[u8; 2]>(b'a', 1);
const GET_ADDRESSES: Opcode = ioctl::opcode::read::<[u8; 92]>(b'a', 3);
const SET_ADDRESSES: Opcode = ioctl::opcode::read_write::<[u8; 92]>(b'a', 4);
const TRANSMIT: Opcode = ioctl::opcode::read_write::<[u8; 56]>(b'a', 5);
const CONNECTOR_INFO: Opcode = ioctl::opcode::read::<[u8; 68]>(b'a', 10);

/// `CEC_CAP_CONNECTOR_INFO`.
const CAP_CONNECTOR_INFO: u32 = 0x100;

#[allow(unsafe_code)]
fn request<const OP: Opcode, const N: usize>(fd: &File, bytes: &mut [u8; N]) -> io::Result<()> {
    // SAFETY: Callers pair each CEC opcode with the corresponding UAPI
    // struct size. The kernel copies bytes, and all byte patterns are valid.
    unsafe { ioctl::ioctl(fd, Updater::<OP, _>::new(bytes))? };
    Ok(())
}

fn c_string(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

fn open(node: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).open(node)
}

fn physical_address(fd: &File) -> io::Result<u16> {
    let mut address = [0; 2];
    request::<PHYSICAL_ADDRESS, 2>(fd, &mut address)?;
    Ok(u16::from_ne_bytes(address))
}

pub(crate) fn probe(node: &Path) -> io::Result<Adapter> {
    let fd = open(node)?;
    let mut caps = [0; 76];
    request::<CAPS, 76>(&fd, &mut caps)?;
    let capabilities = word(&caps, 68);
    let physical_address = physical_address(&fd)?;
    let mut connector = [0; 68];
    let (drm_card, drm_connector_id) = if capabilities & CAP_CONNECTOR_INFO != 0
        && request::<CONNECTOR_INFO, 68>(&fd, &mut connector).is_ok()
        && word(&connector, 0) != 0
    {
        (Some(word(&connector, 4)), Some(word(&connector, 8)))
    } else {
        (None, None)
    };
    Ok(Adapter {
        node: node.to_string_lossy().into_owned(),
        driver: c_string(&caps[..32]),
        name: c_string(&caps[32..64]),
        capabilities,
        physical_address,
        drm_card,
        drm_connector_id,
    })
}

pub(crate) fn adapters(timeout: Duration) -> Vec<Adapter> {
    let Ok(devices) = fs::read_dir("/dev") else {
        return Vec::new();
    };
    let mut paths: Vec<_> = devices
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(b"cec"))
        .map(|entry| entry.path())
        .collect();
    paths.sort_unstable();
    probe_all(&paths, probe, &PROBING, timeout)
}

/// The DRM connector ID of output `name` (e.g. `HDMI-A-1`), from
/// `/sys/class/drm/card<N>-<name>/connector_id`, with its card number.
pub(crate) fn drm_output(name: &str) -> Option<(u32, u32)> {
    let suffix = format!("-{name}");
    fs::read_dir("/sys/class/drm")
        .ok()?
        .filter_map(Result::ok)
        .find_map(|entry| {
            let file_name = entry.file_name();
            let card = file_name
                .to_str()?
                .strip_suffix(suffix.as_str())?
                .strip_prefix("card")?
                .parse()
                .ok()?;
            let id = fs::read_to_string(entry.path().join("connector_id")).ok()?;
            Some((card, id.trim().parse().ok()?))
        })
}

/// Nodes whose probe is still stuck in the kernel. Not probed again until
/// it returns, so a wedged adapter costs one parked thread, not one per call.
static PROBING: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// Probe every node on its own thread and keep the adapters that answered
/// within `timeout`. A node that did not answer is left out (and skipped
/// while its probe is still running).
fn probe_all(
    paths: &[PathBuf],
    probe: fn(&Path) -> io::Result<Adapter>,
    probing: &'static Mutex<Option<HashSet<PathBuf>>>,
    timeout: Duration,
) -> Vec<Adapter> {
    let deadline = Instant::now() + timeout;
    let mut pending = Vec::new();
    for path in paths {
        {
            let mut stuck = probing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !stuck.get_or_insert_with(HashSet::new).insert(path.clone()) {
                continue;
            }
        }
        let (tx, rx) = mpsc::channel();
        let node = path.clone();
        let spawned = thread::Builder::new()
            .name("cec-probe".into())
            .spawn(move || {
                let result = probe(&node);
                probing
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get_or_insert_with(HashSet::new)
                    .remove(&node);
                let _ = tx.send(result);
            });
        if spawned.is_err() {
            probing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get_or_insert_with(HashSet::new)
                .remove(path);
            continue;
        }
        pending.push(rx);
    }
    pending
        .into_iter()
        .filter_map(|rx| {
            let left = deadline.saturating_duration_since(Instant::now());
            rx.recv_timeout(left).ok()?.ok()
        })
        .collect()
}

/// `struct cec_log_addrs` (`linux/cec.h`), 92 bytes: `log_addr[4]` at 0,
/// `log_addr_mask` at 4, `cec_version` 6, `num_log_addrs` 7, `vendor_id` 8,
/// `flags` 12, `osd_name[15]` 16, then the byte arrays
/// `primary_device_type[4]` at 31, `log_addr_type[4]` at 35 and
/// `all_device_types[4]` at 39. They need no alignment, so there is no
/// padding after the 15-byte name (checked with `offsetof` against the
/// kernel header).
fn address_request(claim: Option<&Config>) -> [u8; 92] {
    let mut addresses = [0; 92];
    addresses[..4].fill(0xff);
    addresses[8..12].fill(0xff); // No vendor ID.
    if let Some(config) = claim {
        let name = config.osd_name.as_bytes();
        addresses[6] = 5; // CEC 1.4
        addresses[7] = 1; // One logical address.
        addresses[16..16 + name.len()].copy_from_slice(name);
        let (primary, address_type, all) = config.device_type.kernel_codes();
        addresses[31] = primary;
        addresses[35] = address_type;
        addresses[39] = all;
    }
    addresses
}

fn claim_with(
    mut configure: impl FnMut(bool) -> io::Result<()>,
    mut current_address: impl FnMut() -> Option<u8>,
    timeout: Duration,
) -> io::Result<u8> {
    // An earlier process can leave an address configured and cause EBUSY.
    let _ = configure(false);
    configure(true)?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(address) = current_address() {
            return Ok(address);
        }
        thread::sleep(Duration::from_millis(20));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "CEC logical address was not claimed",
    ))
}

/// `struct cec_msg`, 56 bytes.
#[derive(Debug)]
struct Message([u8; 56]);

impl Message {
    /// `struct cec_msg`: `len` at 16, `timeout` 20, `msg[16]` at 32
    /// (header, opcode, operands), `reply` 48, `rx_status` 49,
    /// `tx_status` 50.
    fn new(initiator: u8, frame: &Frame, reply_timeout: Duration) -> io::Result<Self> {
        frame.validate()?;
        let mut buf = [0; 56];
        let length = 2 + frame.operands.len();
        buf[16..20].copy_from_slice(&u32::try_from(length).unwrap().to_ne_bytes());
        if frame.reply != 0 {
            let millis = u32::try_from(reply_timeout.as_millis()).unwrap_or(u32::MAX);
            buf[20..24].copy_from_slice(&millis.to_ne_bytes());
        }
        buf[32] = initiator << 4 | frame.destination;
        buf[33] = frame.opcode;
        buf[34..32 + length].copy_from_slice(&frame.operands);
        buf[48] = frame.reply;
        Ok(Self(buf))
    }

    fn delivery(&self) -> Delivery {
        let (rx, tx) = (self.0[49], self.0[50]);
        let length = usize::try_from(word(&self.0, 16)).map_or(0, |len| len.min(16));
        let reply = if rx & rx_status::OK != 0 && length >= 2 {
            &self.0[33..32 + length]
        } else {
            &[]
        };
        Delivery::new(tx, rx, reply)
    }
}

/// A kernel CEC adapter (`/dev/cecN`), for [`Session`](crate::Session).
#[derive(Debug)]
pub struct KernelTransport {
    fd: File,
}

impl KernelTransport {
    /// Opens `node` (e.g. `/dev/cec0`) for reading and writing.
    ///
    /// # Errors
    /// The `open` error.
    pub fn open(node: impl AsRef<Path>) -> io::Result<Self> {
        Ok(Self {
            fd: open(node.as_ref())?,
        })
    }

    fn configure(&self, claim: Option<&Config>) -> io::Result<()> {
        request::<SET_ADDRESSES, 92>(&self.fd, &mut address_request(claim))
    }
}

impl Transport for KernelTransport {
    fn claim(&mut self, config: &Config) -> io::Result<u8> {
        claim_with(
            |claim| self.configure(claim.then_some(config)),
            || {
                let mut addresses = [0; 92];
                request::<GET_ADDRESSES, 92>(&self.fd, &mut addresses).ok()?;
                ((addresses[4] != 0 || addresses[5] != 0)
                    && addresses[7] != 0
                    && addresses[0] != 0xff)
                    .then_some(addresses[0])
            },
            config.claim_timeout,
        )
    }

    fn transmit(
        &mut self,
        initiator: u8,
        frame: &Frame,
        reply_timeout: Duration,
    ) -> io::Result<Delivery> {
        let mut message = Message::new(initiator, frame, reply_timeout)?;
        request::<TRANSMIT, 56>(&self.fd, &mut message.0)?;
        Ok(message.delivery())
    }

    fn physical_address(&mut self) -> io::Result<u16> {
        physical_address(&self.fd)
    }

    fn release(&mut self) {
        let _ = self.configure(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PowerStatus;

    #[test]
    fn ioctl_numbers_match_supported_linux_targets() {
        assert_eq!(
            [
                CAPS,
                PHYSICAL_ADDRESS,
                GET_ADDRESSES,
                SET_ADDRESSES,
                TRANSMIT,
                CONNECTOR_INFO
            ],
            [
                0xc04c_6100,
                0x8002_6101,
                0x805c_6103,
                0xc05c_6104,
                0xc038_6105,
                0x8044_610a
            ],
        );
    }

    fn fake_adapter(path: &Path) -> Adapter {
        Adapter {
            node: path.to_string_lossy().into_owned(),
            driver: String::new(),
            name: String::new(),
            capabilities: 0,
            physical_address: 0x1000,
            drm_card: None,
            drm_connector_id: None,
        }
    }

    #[test]
    fn a_wedged_probe_is_left_out_and_not_stacked() {
        static PROBING: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);
        static RELEASE: Mutex<bool> = Mutex::new(false);
        fn probe(path: &Path) -> io::Result<Adapter> {
            if path.ends_with("cec1") {
                while !*RELEASE.lock().unwrap() {
                    thread::sleep(Duration::from_millis(5));
                }
            }
            if path.ends_with("cec2") {
                return Err(io::ErrorKind::NotFound.into());
            }
            Ok(fake_adapter(path))
        }
        let paths: Vec<PathBuf> = ["/dev/cec0", "/dev/cec1", "/dev/cec2"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let started = Instant::now();
        let found = probe_all(&paths, probe, &PROBING, Duration::from_millis(100));
        assert!(started.elapsed() < Duration::from_secs(2));
        let nodes: Vec<_> = found.iter().map(|a| a.node.as_str()).collect();
        assert_eq!(nodes, ["/dev/cec0"]);
        // Still stuck: skipped rather than given a second thread.
        assert!(
            PROBING
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .contains(Path::new("/dev/cec1"))
        );
        let again = probe_all(&paths, probe, &PROBING, Duration::from_millis(100));
        assert_eq!(again.len(), 1);
        *RELEASE.lock().unwrap() = true;
        let deadline = Instant::now() + Duration::from_secs(2);
        while PROBING
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|s| !s.is_empty())
        {
            assert!(Instant::now() < deadline, "the stuck probe never finished");
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            probe_all(&paths, probe, &PROBING, Duration::from_secs(1)).len(),
            2
        );
    }

    #[test]
    fn clears_stale_registration_before_claiming() {
        let mut calls = Vec::new();
        let address = claim_with(
            |claim| {
                calls.push(claim);
                Ok(())
            },
            || Some(4),
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(calls, [false, true]);
        assert_eq!(address, 4);
    }

    #[test]
    fn there_is_no_unregistered_fallback_on_timeout() {
        let error = claim_with(|_| Ok(()), || None, Duration::from_millis(10)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn claims_a_playback_device() {
        let bytes = address_request(Some(&Config::new("Anthias")));
        assert_eq!(&bytes[..8], &[255, 255, 255, 255, 0, 0, 5, 1]);
        assert_eq!(&bytes[16..23], b"Anthias");
        assert_eq!(bytes[23], 0);
        assert_eq!([bytes[31], bytes[35], bytes[39]], [4, 3, 16]);
        assert_eq!(address_request(None)[7], 0);
        // A 14-byte name still leaves the terminating NUL.
        let bytes = address_request(Some(&Config::new("x".repeat(14))));
        assert_eq!(bytes[30], 0);
        let tuner = Config {
            device_type: crate::DeviceType::Tuner,
            ..Config::new("")
        };
        let bytes = address_request(Some(&tuner));
        assert_eq!([bytes[31], bytes[35], bytes[39]], [3, 2, 0x20]);
    }

    #[test]
    fn builds_directed_requests_and_decodes_power_replies() {
        let frame = Frame::give_device_power_status(0);
        let mut message = Message::new(4, &frame, Duration::from_secs(1)).unwrap();
        assert_eq!(word(&message.0, 16), 2);
        assert_eq!(word(&message.0, 20), 1000);
        assert_eq!(&message.0[32..34], &[0x40, 0x8f]);
        assert_eq!(message.0[48], 0x90);
        assert_eq!(message.delivery().power_status(), None);
        // What the kernel writes back for `<Report Power Status>`.
        message.0[16..20].copy_from_slice(&3_u32.to_ne_bytes());
        message.0[33] = 0x90;
        message.0[49] = 1;
        message.0[50] = 1;
        for (value, state) in [
            (0, PowerStatus::On),
            (1, PowerStatus::Standby),
            (2, PowerStatus::TransitionToOn),
            (3, PowerStatus::TransitionToStandby),
            (4, PowerStatus::Other(4)),
        ] {
            message.0[34] = value;
            assert_eq!(message.delivery().power_status(), Some(state));
        }
        message.0[50] = 0x24; // NACK / maximum retries.
        assert_eq!(message.delivery().power_status(), None);
        assert!(!message.delivery().is_acknowledged());
    }

    #[test]
    fn builds_messages_with_operands() {
        let frame = Frame::new(0, 0x47, b"Anthias");
        let message = Message::new(4, &frame, Duration::from_secs(1)).unwrap();
        assert_eq!(word(&message.0, 16), 9);
        assert_eq!(word(&message.0, 20), 0, "no reply, no timeout");
        assert_eq!(&message.0[32..41], b"\x40\x47Anthias");
        assert_eq!(message.0[41], 0);
        assert_eq!(message.0[48], 0);

        let message = Message::new(4, &Frame::new(5, 0x44, &[0x41]), Duration::ZERO).unwrap();
        assert_eq!(&message.0[32..35], &[0x45, 0x44, 0x41]);

        // <Active Source> is broadcast with the physical address 2.1.0.0.
        let message = Message::new(4, &Frame::active_source(0x2100), Duration::ZERO).unwrap();
        assert_eq!(&message.0[32..36], &[0x4f, 0x82, 0x21, 0x00]);
        assert_eq!(word(&message.0, 16), 4);
    }

    #[test]
    fn rejects_oversized_or_misaddressed_frames() {
        for bad in [Frame::new(0, 0x47, &[b'x'; 15]), Frame::new(16, 0x04, &[])] {
            let err = Message::new(4, &bad, Duration::ZERO).err().unwrap();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
        assert!(Message::new(4, &Frame::new(0, 0x47, &[b'x'; 14]), Duration::ZERO).is_ok());
    }

    #[test]
    fn an_acknowledged_frame_without_a_reply_has_none() {
        let frame = Frame::new(0, 0x04, &[]);
        let mut message = Message::new(4, &frame, Duration::ZERO).unwrap();
        message.0[50] = 1;
        let delivery = message.delivery();
        assert!(delivery.is_acknowledged());
        assert_eq!(delivery.reply(), None);
    }
}
