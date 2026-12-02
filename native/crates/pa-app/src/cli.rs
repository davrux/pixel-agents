//! The command line: `[--smoke --server URL --zone Z --seconds N --png OUT --size WxH]
//! [--perf-probe] [--gl] [--perf-overlay]`. The smoke token comes from `PIXEL_SMOKE_TOKEN`, never from an argument
//! (an argument is visible in `ps`).

/// `--smoke` parameters (token from `PIXEL_SMOKE_TOKEN`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmokeArgs {
    /// Server origin.
    pub server: String,
    /// Zone.
    pub zone: String,
    /// Seconds to run.
    pub seconds: u64,
    /// Output PNG.
    pub png: std::path::PathBuf,
    /// Offscreen size.
    pub size: (u32, u32),
}

/// Parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// The windowed client.
    Windowed {
        /// Use the GL backend.
        gl: bool,
        /// Start with the perf overlay on (`--perf-overlay`, or `PIXEL_PERF=1`; the web client's `?perf=1`).
        perf: bool,
    },
    /// Headless smoke run.
    Smoke(SmokeArgs, bool),
    /// Headless perf probe for the resource oracle.
    PerfProbe {
        /// Use the GL backend.
        gl: bool,
    },
}

/// Parses the arguments after the program name.
pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Mode, String> {
    let mut it = args.into_iter();
    let (mut smoke, mut perf, mut gl, mut overlay) = (false, false, false, false);
    let (mut server, mut zone, mut seconds, mut png, mut size) =
        (None, None, None, None, (1400, 813));
    while let Some(a) = it.next() {
        let mut val = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match a.as_str() {
            "--smoke" => smoke = true,
            "--perf-probe" => perf = true,
            "--gl" => gl = true,
            "--perf-overlay" => overlay = true,
            "--server" => server = Some(val("--server")?),
            "--zone" => zone = Some(val("--zone")?),
            "--seconds" => {
                seconds = Some(
                    val("--seconds")?
                        .parse::<u64>()
                        .map_err(|e| format!("--seconds: {e}"))?,
                );
            }
            "--png" => png = Some(std::path::PathBuf::from(val("--png")?)),
            "--size" => {
                let v = val("--size")?;
                let (w, h) = v.split_once('x').ok_or("--size is WxH")?;
                size = (
                    w.parse().map_err(|_| "--size width")?,
                    h.parse().map_err(|_| "--size height")?,
                );
                if size.0 == 0 || size.1 == 0 || size.0 > 8192 || size.1 > 8192 {
                    return Err("--size must be between 1x1 and 8192x8192".into());
                }
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if smoke && perf {
        return Err("--smoke and --perf-probe are exclusive".into());
    }
    if smoke {
        return Ok(Mode::Smoke(
            SmokeArgs {
                server: server.ok_or("--smoke needs --server")?,
                zone: zone.unwrap_or_else(|| "uponu".into()),
                seconds: seconds.unwrap_or(30),
                png: png.ok_or("--smoke needs --png")?,
                size,
            },
            gl,
        ));
    }
    if perf {
        return Ok(Mode::PerfProbe { gl });
    }
    Ok(Mode::Windowed { gl, perf: overlay })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Result<Mode, String> {
        parse_args(v.iter().map(|s| (*s).to_owned()))
    }

    #[test]
    fn the_overlay_has_a_start_flag() {
        assert_eq!(
            a(&["--perf-overlay"]).unwrap(),
            Mode::Windowed {
                gl: false,
                perf: true
            }
        );
    }

    #[test]
    fn smoke_args() {
        let m = a(&[
            "--smoke",
            "--server",
            "http://127.0.0.1:27130",
            "--png",
            "o.png",
            "--size",
            "2560x1440",
        ])
        .unwrap();
        let Mode::Smoke(s, gl) = m else { panic!() };
        assert_eq!(
            (s.zone.as_str(), s.seconds, s.size, gl),
            ("uponu", 30, (2560, 1440), false)
        );
        assert!(a(&["--smoke"]).is_err());
        assert!(a(&["--smoke", "--perf-probe"]).is_err());
        assert!(a(&["--bogus"]).is_err());
        assert!(a(&["--smoke", "--server", "x", "--png", "p", "--size", "0x5"]).is_err());
        assert_eq!(
            a(&["--gl"]).unwrap(),
            Mode::Windowed {
                gl: true,
                perf: false
            }
        );
    }
}
