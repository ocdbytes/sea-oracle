//! Detecting the memory of a Mac.

use std::path::Path;

use crate::Gib;
use crate::hardware::tool::{TOOL_LIMIT, output_of};
use crate::hardware::{HardwareBuilder, free_disk};

/// Parses a number of bytes, as printed by `sysctl -n`.
fn parse_bytes(text: &str) -> Option<Gib> {
    text.trim().parse().ok().map(Gib::from_bytes)
}

/// Probes a Mac: its processor, its memory and its free disk space.
pub(super) fn detect_macos() -> HardwareBuilder {
    // Apple Silicon has one memory pool. An Intel Mac is treated as CPU only.
    // The x86_64 build also runs on Apple Silicon, under Rosetta, so the
    // processor is read at run time too.
    let apple = cfg!(target_arch = "aarch64")
        || output_of("sysctl", &["-n", "hw.optional.arm64"], TOOL_LIMIT)
            .is_some_and(|text| text.trim() == "1");
    HardwareBuilder {
        name: output_of("sysctl", &["-n", "machdep.cpu.brand_string"], TOOL_LIMIT)
            .map(|name| name.trim().to_owned())
            .unwrap_or_default(),
        ram: output_of("sysctl", &["-n", "hw.memsize"], TOOL_LIMIT)
            .and_then(|text| parse_bytes(&text)),
        shared: apple,
        apple,
        disk: free_disk(Path::new(".")),
        ..HardwareBuilder::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_output_of_sysctl() {
        assert_eq!(parse_bytes("25769803776\n"), Some(Gib::new(24.0)));
        assert_eq!(parse_bytes("n/a"), None);
    }
}
