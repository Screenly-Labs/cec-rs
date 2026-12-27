# cec-rs

Synchronous HDMI-CEC control for Linux, straight over the kernel CEC interface (`/dev/cecN`, `linux/cec.h`). No libcec and no `cec-ctl`: power status, power on and standby, One Touch Play (switch the TV to this input), remote-control keys, and raw messages.

It was extracted from [Anthias](https://github.com/Screenly/Anthias)' display control, where it has driven TVs from Raspberry Pis, and is shared with Screenly's other players. It sits alongside [samsung-rs](https://github.com/Screenly-Labs/samsung-rs), [necpd](https://github.com/Screenly-Labs/necpd) and [lg-rs](https://github.com/Screenly-Labs/lg-rs) and follows their conventions: synchronous, no async runtime, CalVer releases, Apache-2.0.

The crate builds on every platform. Off Linux, `adapters()` is empty and opening an adapter returns `ErrorKind::Unsupported`, so code using it still builds and tests everywhere.

## Using the library

Add it as a git-tag dependency. The crates.io name `cec-rs` belongs to an unrelated libcec wrapper, so this crate is not published there.

```toml
[dependencies]
cec-rs = { git = "https://github.com/Screenly-Labs/cec-rs", tag = "v2026.12.0" }
```

```rust,no_run
use cec_rs::{Adapter, Config, UiCommand, address};

# fn main() -> std::io::Result<()> {
// Find the adapter for HDMI-A-1 through the kernel's DRM connector
// mapping, rather than guessing that HDMI-A-N is /dev/cec(N-1).
let adapter = Adapter::for_output("HDMI-A-1").expect("no CEC adapter on HDMI-A-1");

// Claims a playback logical address; released when `session` drops.
let mut session = adapter.open(Config::new("Signage"))?;

println!("TV power: {:?}", session.power_status(address::TV)?);
let sent = session.power_on()?; // <Image View On>, then <Set OSD Name>
if !sent[0].is_acknowledged() {
    // Some TVs ignore <Image View On> but honour the Power On Function key.
    session.power_on_function()?;
}
session.one_touch_play()?; // wake the TV and switch it to this input
session.press(address::TV, UiCommand::VolumeUp)?;
session.standby(address::TV)?;
# Ok(())
# }
```

Every call blocks until the kernel reports the outcome. A message nobody acknowledged is a `Delivery` with `Outcome::NotAcknowledged`, not an error; errors are `std::io::Error` with the kernel's errno kept. `with_timeout` runs a call on a worker thread with a hard deadline, for drivers that can wedge in an ioctl, and keeps a lock you hand it held until the stuck call really returns.

`cec_rs::sequence` has the frame sequences on their own (`power_on`, `one_touch_play`, `key_press`) for callers that schedule them themselves, and `Session::transmit` sends any list of `Frame`s under one claim.

### Testing without hardware

`Session` is generic over `Transport`. `MockTransport` is a scripted adapter: it checks every frame the session sends and answers with the scripted result.

```rust
use cec_rs::{Config, Delivery, Frame, MockTransport, Session, UiCommand};

let mock = MockTransport::new()
    .expect(Frame::new(0, 0x44, &[0x6c]), Ok(Delivery::acknowledged()))
    .expect(Frame::new(0, 0x45, &[]), Ok(Delivery::acknowledged()));
let mut session = Session::new(mock, Config::new("Signage")).unwrap();
let sent = session.power_off_function().unwrap();
assert!(sent[0].is_acknowledged());
session.close().assert_done();
```

## The `cec-rs` tool

Build it with `cargo build --release --features cli`, or take a static Linux binary from the [releases](https://github.com/Screenly-Labs/cec-rs/releases). The user needs read/write access to `/dev/cecN` (usually the `video` group, or root).

```text
cec-rs list                          # adapters, physical addresses, DRM connectors
cec-rs status                        # the TV's power status
cec-rs --output HDMI-A-1 on          # wake the TV on HDMI-A-1
cec-rs standby
cec-rs play                          # One Touch Play
cec-rs key volume_up mute
cec-rs key power_on_function         # 0x6d, for TVs that ignore <Image View On>
cec-rs --to 5 key volume_down        # to the audio system
cec-rs raw 0x8c                      # <Give Device Vendor ID>
cec-rs keys                          # every key name
```

The exit status is 0 when every message that counts was acknowledged, 1 when one was not or the adapter failed, and 2 for a usage error.

## Releases

Versions are CalVer, `YYYY.M.PATCH`, tagged `vYYYY.M.PATCH`. The release workflow checks the tag matches `Cargo.toml`, cross-builds the CLI for x86_64, aarch64 and armv7 Linux (static musl), and publishes the archives with `SHA256SUMS`, keyless cosign bundles and build provenance attestations.

## License

Apache-2.0. See [LICENSE](LICENSE).
