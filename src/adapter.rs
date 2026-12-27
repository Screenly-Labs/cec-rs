//! Adapter discovery.

use std::io;
use std::path::Path;
use std::time::Duration;

use crate::{Config, KernelTransport, Session};

/// `CEC_CAP_TRANSMIT`: the adapter can send messages.
pub const CAP_TRANSMIT: u32 = 0x004;

/// How long [`adapters`] waits for all adapter probes together. They only
/// read driver state, so a healthy adapter answers at once; a wedged
/// driver must not hold up a caller that enumerates before every query.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// A kernel CEC adapter (`/dev/cecN`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    /// The device node, e.g. `/dev/cec0`.
    pub node: String,
    /// The kernel driver.
    pub driver: String,
    /// The adapter name.
    pub name: String,
    /// `CEC_CAP_*` bits.
    pub capabilities: u32,
    /// The HDMI physical address (`0x1000` is 1.0.0.0); `0xffff` when
    /// there is no HDMI link.
    pub physical_address: u16,
    /// The DRM card the adapter belongs to, when the driver reports it.
    pub drm_card: Option<u32>,
    /// The DRM connector ID (not the `HDMI-A-N` name) it belongs to.
    pub drm_connector_id: Option<u32>,
}

impl Adapter {
    /// Reads the adapter at `node`.
    ///
    /// # Errors
    /// The `open` or ioctl error; `Unsupported` off Linux.
    pub fn probe(node: impl AsRef<Path>) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        return crate::linux::probe(node.as_ref());
        #[cfg(not(target_os = "linux"))]
        {
            let _ = node;
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    /// Whether a display is connected (the adapter has a physical address).
    #[must_use]
    pub fn has_link(&self) -> bool {
        self.physical_address != 0xffff
    }

    /// Whether the adapter can send messages.
    #[must_use]
    pub fn can_transmit(&self) -> bool {
        self.capabilities & CAP_TRANSMIT != 0
    }

    /// The physical address as `a.b.c.d`.
    #[must_use]
    pub fn physical_address_string(&self) -> String {
        let [hi, lo] = self.physical_address.to_be_bytes();
        format!("{}.{}.{}.{}", hi >> 4, hi & 0xf, lo >> 4, lo & 0xf)
    }

    /// The adapter on DRM card `card`, connector ID `connector_id`.
    #[must_use]
    pub fn for_connector(card: u32, connector_id: u32) -> Option<Self> {
        adapters()
            .into_iter()
            .find(|a| a.drm_card == Some(card) && a.drm_connector_id == Some(connector_id))
    }

    /// The adapter for DRM output `name`, e.g. `HDMI-A-1`, found through
    /// the kernel's connector mapping rather than by guessing that
    /// `HDMI-A-N` is `/dev/cec(N-1)`. `None` off Linux, for an unknown
    /// output, or when the driver does not report connectors.
    #[must_use]
    pub fn for_output(name: &str) -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            let (card, connector_id) = crate::linux::drm_output(name)?;
            Self::for_connector(card, connector_id)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = name;
            None
        }
    }

    /// Opens the adapter and claims a logical address on it.
    ///
    /// # Errors
    /// As [`KernelTransport::open`] and [`Session::new`].
    pub fn open(&self, config: Config) -> io::Result<Session<KernelTransport>> {
        Session::new(KernelTransport::open(&self.node)?, config)
    }
}

/// Every adapter that answered its probe within [`PROBE_TIMEOUT`], in
/// node order. Empty off Linux.
#[must_use]
pub fn adapters() -> Vec<Adapter> {
    adapters_within(PROBE_TIMEOUT)
}

/// As [`adapters`], with a different overall probe timeout. An adapter
/// whose probe is still stuck in the kernel is left out, and not
/// probed again until that probe returns.
#[must_use]
pub fn adapters_within(timeout: Duration) -> Vec<Adapter> {
    #[cfg(target_os = "linux")]
    return crate::linux::adapters(timeout);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = timeout;
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_and_transmit_come_from_the_kernel_fields() {
        let mut adapter = Adapter {
            node: "/dev/cec0".into(),
            driver: String::new(),
            name: String::new(),
            capabilities: 0x10f,
            physical_address: 0x2100,
            drm_card: Some(1),
            drm_connector_id: Some(35),
        };
        assert!(adapter.has_link() && adapter.can_transmit());
        assert_eq!(adapter.physical_address_string(), "2.1.0.0");
        adapter.physical_address = 0xffff;
        adapter.capabilities = 0x100;
        assert!(!adapter.has_link() && !adapter.can_transmit());
    }
}
