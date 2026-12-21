//! Detecting the memory and the GPUs of a Linux machine.

use std::path::Path;

use crate::Gib;
use crate::hardware::tool::{TOOL_LIMIT, output_of};
use crate::hardware::{HardwareBuilder, VRAM_RESERVE_SMALL, free_disk};

/// Parses the `MemTotal` line of `/proc/meminfo`, which is in KiB.
fn parse_meminfo(text: &str) -> Option<Gib> {
    let line = text.lines().find(|line| line.starts_with("MemTotal:"))?;
    line.split_whitespace()
        .nth(1)?
        .parse()
        .ok()
        .map(Gib::from_kib)
}

/// Parses the output of
/// `nvidia-smi --query-gpu=memory.total --format=csv,noheader,nounits`.
///
/// The output has one line per GPU with its memory in MiB. Returns the
/// memory of each GPU.
fn parse_nvidia_smi(text: &str) -> Vec<Gib> {
    text.lines()
        .filter_map(|line| line.trim().parse::<f64>().ok())
        .map(Gib::from_mib)
        .collect()
}

/// Returns the memory of each AMD GPU, read from sysfs below `drm`.
///
/// The amdgpu driver writes the VRAM of each card in bytes to
/// `card<N>/device/mem_info_vram_total`. `drm` is `/sys/class/drm` on a real
/// system.
///
/// A card whose memory is not above [`VRAM_RESERVE_SMALL`] is left out,
/// because it has no usable memory by itself. This keeps an integrated GPU
/// with a small memory carve-out out of the cards.
fn amd_vram(drm: &Path) -> Vec<Gib> {
    let Ok(entries) = std::fs::read_dir(drm) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        // Skip connector entries such as `card0-DP-1`.
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.strip_prefix("card")
                .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()))
        })
        .filter_map(|entry| {
            let file = entry.path().join("device").join("mem_info_vram_total");
            std::fs::read_to_string(file)
                .ok()?
                .trim()
                .parse::<f64>()
                .ok()
        })
        .map(Gib::from_bytes)
        .filter(|card| *card > VRAM_RESERVE_SMALL)
        .collect()
}

/// Returns the memory of each NVIDIA GPU, or none when `nvidia-smi` fails.
fn nvidia_vram() -> Vec<Gib> {
    output_of(
        "nvidia-smi",
        &["--query-gpu=memory.total", "--format=csv,noheader,nounits"],
        TOOL_LIMIT,
    )
    .map_or_else(Vec::new, |text| parse_nvidia_smi(&text))
}

/// Probes a Linux machine: its memory, its GPUs and its free disk space.
pub(super) fn detect_linux() -> HardwareBuilder {
    // A machine with an NVIDIA card often also has an integrated AMD GPU with
    // a small memory carve-out. Counting both would overstate the GPU memory.
    let nvidia = nvidia_vram();
    let cards = if nvidia.iter().any(|card| *card > Gib::ZERO) {
        nvidia
    } else {
        amd_vram(Path::new("/sys/class/drm"))
    };
    HardwareBuilder {
        name: std::env::consts::OS.to_owned(),
        ram: std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| parse_meminfo(&text)),
        cards,
        disk: free_disk(Path::new(".")),
        ..HardwareBuilder::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo_and_the_output_of_nvidia_smi() {
        let meminfo = "MemTotal:       65750508 kB\nMemFree:         1234567 kB\n";
        assert_eq!(parse_meminfo(meminfo), Some(Gib::from_kib(65_750_508.0)));
        assert_eq!(parse_meminfo("MemFree: 1 kB\n"), None);

        // Two GPUs of 24564 MiB each.
        let card = Gib::from_mib(24_564.0);
        assert_eq!(parse_nvidia_smi("24564\n24564\n"), [card, card]);
        assert!(parse_nvidia_smi("command not found\n").is_empty());
    }

    #[test]
    fn amd_vram_lists_the_cards_and_skips_connectors() {
        let drm = crate::fixtures::temp("drm");
        let write = |card: &str, bytes: &str| {
            let dir = drm.join(card).join("device");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("mem_info_vram_total"), bytes).unwrap();
        };
        write("card0", "17163091968\n");
        write("card1", "8589934592\n");
        write("card0-DP-1", "999999999999\n");
        // An integrated GPU with 512 MiB, and a card of exactly the reserve.
        write("card3", "536870912\n");
        write("card4", "1610612736\n");
        std::fs::create_dir_all(drm.join("card2").join("device")).unwrap();

        let mut cards = amd_vram(&drm);
        std::fs::remove_dir_all(&drm).unwrap();
        // The order of a folder is not fixed.
        cards.sort_by(Gib::total_cmp);
        let expected = [8_589_934_592.0, 17_163_091_968.0].map(Gib::from_bytes);
        assert_eq!(cards, expected);
        assert!(amd_vram(Path::new("/nonexistent/drm")).is_empty());
    }
}
