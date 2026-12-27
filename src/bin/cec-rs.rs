//! `cec-rs`: drive a display over HDMI-CEC from a shell, without
//! `cec-ctl` or libcec.
//!
//! ```text
//! cec-rs list
//! cec-rs status
//! cec-rs --output HDMI-A-1 on
//! cec-rs --device /dev/cec1 standby
//! cec-rs key volume_up
//! cec-rs key power_off_function
//! cec-rs --to 5 raw 0x8c
//! ```

use std::process::ExitCode;

use cec_rs::{Adapter, Config, Delivery, Frame, Outcome, Session, UiCommand, address};

const USAGE: &str = "\
usage: cec-rs [--device NODE | --output NAME] [--name OSD] [--to ADDR] COMMAND
       cec-rs --version

--device picks an adapter by node (/dev/cec0), --output by DRM output
(HDMI-A-1). By default the first adapter with a connected display is
used. --name is the OSD name the TV shows (default cec-rs). --to is the
destination logical address, 0-15 (default 0, the TV).

commands:
  list                  adapters, physical addresses and DRM connectors
  status                the destination's power status
  on                    <Image View On> to the TV, then <Set OSD Name>
  standby               <Standby> to the destination
  play                  One Touch Play: wake the TV and switch it to this input
  key KEY...            press and release keys at the destination (see `keys`)
  raw OPCODE [BYTE...]  send one message to the destination
  keys                  list key names

Exit status: 0 when every message that counts was acknowledged, 1 when
one was not or the adapter failed, 2 for a usage error.";

struct Options {
    device: Option<String>,
    output: Option<String>,
    name: String,
    to: u8,
    command: Vec<String>,
}

fn byte(text: &str) -> Result<u8, String> {
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u8::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| format!("not a byte: {text}"))
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        device: None,
        output: None,
        name: "cec-rs".into(),
        to: address::TV,
        command: Vec::new(),
    };
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--device" => options.device = Some(value()?),
            "--output" => options.output = Some(value()?),
            "--name" => options.name = value()?,
            "--to" => {
                options.to = byte(&value()?)?;
                if options.to > 0xf {
                    return Err("--to is 0-15".into());
                }
            }
            flag if flag.starts_with("--") && options.command.is_empty() => {
                return Err(format!("unknown option {flag}"));
            }
            _ => {
                options.command.push(arg);
                options.command.extend(args);
                break;
            }
        }
    }
    Ok(options)
}

fn pick(options: &Options) -> Result<Adapter, String> {
    if let Some(node) = &options.device {
        return Adapter::probe(node).map_err(|err| format!("{node}: {err}"));
    }
    if let Some(output) = &options.output {
        return Adapter::for_output(output)
            .ok_or_else(|| format!("no CEC adapter reports DRM output {output}"));
    }
    cec_rs::adapters()
        .into_iter()
        .find(|a| a.has_link() && a.can_transmit())
        .ok_or_else(|| "no CEC adapter with a connected display".into())
}

fn describe(delivery: &Delivery) -> &'static str {
    match delivery.outcome() {
        Outcome::Acknowledged => "acknowledged",
        Outcome::NotAcknowledged => "not acknowledged",
        Outcome::Failed => "failed",
    }
}

/// Prints each delivery; true when the first `required` were acknowledged.
fn report(frames: &[Frame], sent: &[Delivery], required: usize) -> bool {
    for (frame, delivery) in frames.iter().zip(sent) {
        println!(
            "{:#04x} to {:x}: {} (tx_status {:#04x})",
            frame.opcode,
            frame.destination,
            describe(delivery),
            delivery.tx_status()
        );
        if let Some(reply) = delivery.reply() {
            let bytes: Vec<_> = reply.iter().map(|b| format!("{b:#04x}")).collect();
            println!("  reply: {}", bytes.join(" "));
        }
    }
    sent.len() >= required && sent[..required].iter().all(Delivery::is_acknowledged)
}

fn send(
    session: &mut Session<cec_rs::KernelTransport>,
    frames: &[Frame],
    required: usize,
) -> Result<bool, String> {
    let sent = session.transmit(frames).map_err(|err| err.to_string())?;
    Ok(report(frames, &sent, required))
}

fn run(options: &Options) -> Result<bool, String> {
    let (command, rest) = options
        .command
        .split_first()
        .ok_or_else(|| "no command".to_string())?;
    match command.as_str() {
        "list" => {
            for a in cec_rs::adapters() {
                let drm = match (a.drm_card, a.drm_connector_id) {
                    (Some(card), Some(id)) => format!("card{card} connector {id}"),
                    _ => "no DRM connector".into(),
                };
                let link = if a.has_link() {
                    a.physical_address_string()
                } else {
                    "no link".into()
                };
                println!("{}\t{}\t{}\t{link}\t{drm}", a.node, a.driver, a.name);
            }
            return Ok(true);
        }
        "keys" => {
            for key in UiCommand::ALL {
                println!("{key}\t{:#04x}", key.code());
            }
            return Ok(true);
        }
        _ => {}
    }
    let adapter = pick(options)?;
    let mut session = adapter
        .open(Config::new(options.name.clone()))
        .map_err(|err| format!("{}: {err}", adapter.node))?;
    let name = options.name.as_bytes();
    match (command.as_str(), rest) {
        ("status", []) => {
            let frame = Frame::give_device_power_status(options.to);
            let delivery = session.send(&frame).map_err(|err| err.to_string())?;
            if let Some(status) = delivery.power_status() {
                println!("{status}");
                Ok(true)
            } else {
                println!("no answer ({})", describe(&delivery));
                Ok(false)
            }
        }
        ("on", []) => send(&mut session, &cec_rs::sequence::power_on(name), 1),
        ("standby", []) => send(&mut session, &[Frame::standby(options.to)], 1),
        ("play", []) => {
            let frames = cec_rs::sequence::one_touch_play(adapter.physical_address, name);
            send(&mut session, &frames, 2)
        }
        ("key", keys) if !keys.is_empty() => {
            let mut ok = true;
            for key in keys {
                let key = UiCommand::parse(key).ok_or_else(|| format!("unknown key {key}"))?;
                let frames = cec_rs::sequence::key_press(options.to, key);
                ok &= send(&mut session, &frames, 1)?;
            }
            Ok(ok)
        }
        ("raw", [opcode, operands @ ..]) => {
            let operands = operands
                .iter()
                .map(|b| byte(b))
                .collect::<Result<Vec<_>, _>>()?;
            let frame = Frame::new(options.to, byte(opcode)?, &operands);
            send(&mut session, &[frame], 1)
        }
        _ => Err(format!("bad command: {}", options.command.join(" "))),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("cec-rs {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return if args.is_empty() {
            ExitCode::from(2)
        } else {
            ExitCode::SUCCESS
        };
    }
    let options = match parse(args.into_iter()) {
        Ok(options) => options,
        Err(err) => {
            eprintln!("cec-rs: {err}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("cec-rs: {err}");
            ExitCode::FAILURE
        }
    }
}
