//! The memory and disk of a machine, and their detection.
//!
//! A machine has one of three memory layouts:
//!
//! - A GPU with its own memory, next to the system RAM.
//! - One pool that CPU and GPU share, as on Apple Silicon.
//! - No GPU. The model then runs from system RAM.
//!
//! [`Hardware::detect`] probes the machine and returns a [`HardwareBuilder`].
//! The caller can replace any detected value before it builds the
//! [`Hardware`], for example with values from the command line.
//!
//! Detection runs system tools and parses their output. Each parser is a
//! separate function, so it is tested with sample output and does not need
//! the tool or the operating system.

use std::error::Error;
use std::fmt;
use std::path::Path;
use std::process::Command;

use crate::Gib;

// The reserves follow the values that the engines themselves use.
// `models.md` section 12 quotes the source of each one.

/// Memory left to the operating system when CPU and GPU share one pool.
const SHARED_RESERVE: Gib = Gib::new(8.0);
/// System RAM left to the operating system when the GPU has its own memory.
const RAM_RESERVE: Gib = Gib::new(6.0);
/// GPU memory that the driver and the desktop keep on a card of up to 16 GiB.
const VRAM_RESERVE_SMALL: Gib = Gib::new(1.5);
/// GPU memory that the driver and the desktop keep on a larger card.
const VRAM_RESERVE_LARGE: Gib = Gib::new(1.0);
/// The largest card that gets [`VRAM_RESERVE_SMALL`].
const SMALL_CARD: Gib = Gib::new(16.0);

/// The error returned when a [`Hardware`] cannot be built.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HardwareError {
    /// The system memory was not detected and not given.
    UnknownMemory,
}

impl fmt::Display for HardwareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownMemory => f.write_str("the system memory is unknown"),
        }
    }
}

impl Error for HardwareError {}

/// The memory and disk of one machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Hardware {
    name: String,
    ram: Gib,
    vram: Gib,
    shared: bool,
    apple: bool,
    disk: Option<Gib>,
    reserve: Gib,
    gpu_reserve: Gib,
}

impl Hardware {
    /// Probes this machine and returns a builder that holds what was found.
    ///
    /// | System | Memory | GPU memory |
    /// |---|---|---|
    /// | macOS | `sysctl` | shared pool on Apple Silicon |
    /// | Linux | `/proc/meminfo` | NVIDIA through `nvidia-smi`, AMD through sysfs |
    /// | Windows | PowerShell, `Win32_ComputerSystem` | NVIDIA through `nvidia-smi` |
    ///
    /// A value that cannot be detected stays unset, and the caller must
    /// supply it. Intel GPUs, and AMD GPUs on Windows, are not detected.
    pub fn detect() -> HardwareBuilder {
        match std::env::consts::OS {
            "macos" => detect_macos(),
            "windows" => detect_windows(),
            _ => detect_linux(),
        }
    }

    /// Returns an empty builder for a machine that is described by hand.
    pub fn builder() -> HardwareBuilder {
        HardwareBuilder::default()
    }

    /// Returns the CPU or system name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the system RAM.
    pub fn ram(&self) -> Gib {
        self.ram
    }

    /// Returns the memory of all GPUs together. Zero on shared memory.
    pub fn vram(&self) -> Gib {
        self.vram
    }

    /// Returns true when CPU and GPU share one memory pool.
    pub fn is_shared(&self) -> bool {
        self.shared
    }

    /// Returns true when the machine is an Apple Silicon Mac.
    pub fn is_apple(&self) -> bool {
        self.apple
    }

    /// Returns the free disk space, when it is known.
    pub fn disk(&self) -> Option<Gib> {
        self.disk
    }

    /// Returns the system memory that is left to the operating system.
    pub fn reserve(&self) -> Gib {
        self.reserve
    }

    /// Returns true when the machine has no GPU memory and no shared pool.
    ///
    /// A model then runs on the CPU from system RAM.
    pub fn is_cpu_only(&self) -> bool {
        !self.shared && self.vram == Gib::ZERO
    }

    /// Returns the GPU memory that is left to the driver and the desktop.
    ///
    /// Zero on shared memory and without a GPU.
    pub fn gpu_reserve(&self) -> Gib {
        self.gpu_reserve
    }

    /// Returns the memory a model can use on the GPU or in the shared pool.
    pub fn gpu_pool(&self) -> Gib {
        if self.shared {
            self.ram.saturating_sub(self.reserve)
        } else {
            self.vram.saturating_sub(self.gpu_reserve)
        }
    }

    /// Returns the system RAM a model can use in addition to [`Self::gpu_pool`].
    ///
    /// Zero on shared memory, because the shared pool is counted once.
    pub fn ram_pool(&self) -> Gib {
        if self.shared {
            Gib::ZERO
        } else {
            self.ram.saturating_sub(self.reserve)
        }
    }
}

/// A builder for [`Hardware`].
#[derive(Clone, Debug, Default)]
#[must_use = "a builder does nothing until `build` is called"]
pub struct HardwareBuilder {
    name: String,
    ram: Option<Gib>,
    vram: Gib,
    shared: bool,
    apple: bool,
    disk: Option<Gib>,
    reserve: Option<Gib>,
    gpu_reserve: Option<Gib>,
}

impl HardwareBuilder {
    /// Sets the CPU or system name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Sets the system RAM.
    pub fn ram(mut self, ram: Gib) -> Self {
        self.ram = Some(ram);
        self
    }

    /// Sets the memory of all GPUs together.
    ///
    /// This describes a GPU with its own memory, so it also clears the shared
    /// memory layout and the Apple Silicon flag.
    pub fn vram(mut self, vram: Gib) -> Self {
        self.vram = vram;
        self.shared = false;
        self.apple = false;
        self
    }

    /// Sets whether CPU and GPU share one memory pool.
    pub fn shared(mut self, shared: bool) -> Self {
        self.shared = shared;
        self
    }

    /// Sets whether the machine is an Apple Silicon Mac.
    ///
    /// An Apple Silicon Mac has shared memory, so `true` also selects the
    /// shared memory layout.
    pub fn apple_silicon(mut self, apple: bool) -> Self {
        self.apple = apple;
        self.shared |= apple;
        self
    }

    /// Sets the free disk space.
    pub fn disk(mut self, disk: Gib) -> Self {
        self.disk = Some(disk);
        self
    }

    /// Sets the system memory that is left to the operating system.
    ///
    /// The default is 8 GiB on shared memory and 6 GiB otherwise.
    pub fn reserve(mut self, reserve: Gib) -> Self {
        self.reserve = Some(reserve);
        self
    }

    /// Sets the GPU memory that is left to the driver and the desktop.
    ///
    /// The default is 1.5 GiB for a card of up to 16 GiB and 1 GiB for a
    /// larger card. The value is not used on shared memory.
    pub fn gpu_reserve(mut self, reserve: Gib) -> Self {
        self.gpu_reserve = Some(reserve);
        self
    }

    /// Builds the hardware description.
    ///
    /// # Errors
    ///
    /// Returns [`HardwareError::UnknownMemory`] when the system RAM was
    /// neither detected nor set.
    pub fn build(self) -> Result<Hardware, HardwareError> {
        let default = if self.shared {
            SHARED_RESERVE
        } else {
            RAM_RESERVE
        };
        let vram = if self.shared { Gib::ZERO } else { self.vram };
        let gpu_default = if vram == Gib::ZERO {
            Gib::ZERO
        } else if vram <= SMALL_CARD {
            VRAM_RESERVE_SMALL
        } else {
            VRAM_RESERVE_LARGE
        };
        Ok(Hardware {
            name: self.name,
            ram: self.ram.ok_or(HardwareError::UnknownMemory)?,
            vram,
            shared: self.shared,
            apple: self.apple && self.shared,
            disk: self.disk,
            reserve: self.reserve.unwrap_or(default),
            gpu_reserve: if vram == Gib::ZERO {
                Gib::ZERO
            } else {
                self.gpu_reserve.unwrap_or(gpu_default)
            },
        })
    }
}

/// Runs a command and returns its standard output, or `None` when it fails.
fn output_of(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Parses a number of bytes, as printed by `sysctl -n` or PowerShell.
fn parse_bytes(text: &str) -> Option<Gib> {
    text.trim().parse().ok().map(Gib::from_bytes)
}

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
/// The output has one line per GPU with its memory in MiB. Returns the sum.
fn parse_nvidia_smi(text: &str) -> Gib {
    let mib: f64 = text
        .lines()
        .filter_map(|line| line.trim().parse::<f64>().ok())
        .sum();
    Gib::from_mib(mib)
}

/// Returns the free space of the disk that holds `path`.
///
/// `path` need not exist yet: the nearest folder above it that exists is
/// measured. Returns `None` when the space cannot be found, which is always
/// the case on Windows for now.
#[must_use]
pub fn free_disk(path: &Path) -> Option<Gib> {
    // The last ancestor of a relative path is empty and stands for the
    // current folder.
    let existing = path
        .ancestors()
        .map(|ancestor| {
            if ancestor.as_os_str().is_empty() {
                Path::new(".")
            } else {
                ancestor
            }
        })
        .find(|ancestor| ancestor.exists())?;
    output_of("df", &["-k", &existing.to_string_lossy()]).and_then(|text| parse_df(&text))
}

/// Parses the output of `df -k PATH` and returns the available space.
///
/// The output has a header line, then one line with the columns filesystem,
/// blocks, used and available, in KiB.
fn parse_df(text: &str) -> Option<Gib> {
    let available = text.lines().nth(1)?.split_whitespace().nth(3)?;
    available.parse().ok().map(Gib::from_kib)
}

/// Returns the memory of all AMD GPUs, read from sysfs below `drm`.
///
/// The amdgpu driver writes the VRAM of each card in bytes to
/// `card<N>/device/mem_info_vram_total`. `drm` is `/sys/class/drm` on a real
/// system.
fn amd_vram(drm: &Path) -> Gib {
    let Ok(entries) = std::fs::read_dir(drm) else {
        return Gib::ZERO;
    };
    let bytes: f64 = entries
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
        .sum();
    Gib::from_bytes(bytes)
}

/// Returns the memory of all NVIDIA GPUs, or zero when `nvidia-smi` fails.
fn nvidia_vram() -> Gib {
    output_of(
        "nvidia-smi",
        &["--query-gpu=memory.total", "--format=csv,noheader,nounits"],
    )
    .map_or(Gib::ZERO, |text| parse_nvidia_smi(&text))
}

fn detect_macos() -> HardwareBuilder {
    // Apple Silicon has one memory pool. An Intel Mac is treated as CPU only.
    let apple = cfg!(target_arch = "aarch64");
    HardwareBuilder {
        name: output_of("sysctl", &["-n", "machdep.cpu.brand_string"])
            .map(|name| name.trim().to_owned())
            .unwrap_or_default(),
        ram: output_of("sysctl", &["-n", "hw.memsize"]).and_then(|text| parse_bytes(&text)),
        shared: apple,
        apple,
        disk: free_disk(Path::new(".")),
        ..HardwareBuilder::default()
    }
}

fn detect_linux() -> HardwareBuilder {
    // A machine with an NVIDIA card often also has an integrated AMD GPU with
    // a small memory carve-out. Counting both would overstate the GPU memory.
    let nvidia = nvidia_vram();
    let vram = if nvidia > Gib::ZERO {
        nvidia
    } else {
        amd_vram(Path::new("/sys/class/drm"))
    };
    HardwareBuilder {
        name: std::env::consts::OS.to_owned(),
        ram: std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| parse_meminfo(&text)),
        vram,
        disk: free_disk(Path::new(".")),
        ..HardwareBuilder::default()
    }
}

// ponytail: written from the documentation of the two CIM classes and not
// run on Windows. Only NVIDIA GPUs are found. `Win32_VideoController` holds
// the adapter memory in a 32-bit field, so it cannot report more than 4 GiB.
fn detect_windows() -> HardwareBuilder {
    let powershell = |script: &str| {
        output_of(
            "powershell",
            &["-NoProfile", "-NonInteractive", "-Command", script],
        )
    };
    HardwareBuilder {
        name: std::env::consts::OS.to_owned(),
        ram: powershell("(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory")
            .and_then(|text| parse_bytes(&text)),
        vram: nvidia_vram(),
        disk: powershell("(Get-PSDrive -Name (Get-Location).Drive.Name).Free")
            .and_then(|text| parse_bytes(&text)),
        ..HardwareBuilder::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_needs_the_system_memory() {
        assert_eq!(
            Hardware::builder().build(),
            Err(HardwareError::UnknownMemory)
        );
    }

    #[test]
    fn pools_of_a_machine_with_a_separate_gpu() {
        let hw = Hardware::builder()
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .build()
            .unwrap();
        assert_eq!(hw.gpu_pool(), Gib::new(23.0));
        assert_eq!(hw.ram_pool(), Gib::new(26.0));
        assert!(!hw.is_cpu_only());
    }

    #[test]
    fn a_machine_without_a_gpu_is_cpu_only() {
        let hw = Hardware::builder().ram(Gib::new(32.0)).build().unwrap();
        assert!(hw.is_cpu_only());
        assert_eq!(hw.gpu_pool(), Gib::ZERO);
        assert_eq!(hw.ram_pool(), Gib::new(26.0));
    }

    #[test]
    fn shared_memory_is_counted_once() {
        let hw = Hardware::builder()
            .ram(Gib::new(24.0))
            .shared(true)
            .build()
            .unwrap();
        assert_eq!(hw.gpu_pool(), Gib::new(16.0));
        assert_eq!(hw.ram_pool(), Gib::ZERO);
        assert_eq!(hw.vram(), Gib::ZERO);
    }

    #[test]
    fn a_given_reserve_replaces_the_default() {
        let hw = Hardware::builder()
            .ram(Gib::new(24.0))
            .shared(true)
            .reserve(Gib::new(6.0))
            .build()
            .unwrap();
        assert_eq!(hw.gpu_pool(), Gib::new(18.0));
    }

    #[test]
    fn a_given_gpu_reserve_replaces_the_default() {
        let card = |reserve: Option<f64>| {
            let builder = Hardware::builder().ram(Gib::new(32.0)).vram(Gib::new(24.0));
            let builder = match reserve {
                Some(reserve) => builder.gpu_reserve(Gib::new(reserve)),
                None => builder,
            };
            builder.build().unwrap()
        };
        assert_eq!(card(None).gpu_reserve(), Gib::new(1.0));
        assert_eq!(card(Some(0.25)).gpu_pool(), Gib::new(23.75));
        // Shared memory has no separate GPU memory to reserve.
        let mac = Hardware::builder()
            .ram(Gib::new(24.0))
            .shared(true)
            .gpu_reserve(Gib::new(3.0))
            .build()
            .unwrap();
        assert_eq!(
            (mac.gpu_reserve(), mac.gpu_pool()),
            (Gib::ZERO, Gib::new(16.0))
        );
    }

    #[test]
    fn a_given_vram_describes_another_machine() {
        let detected = HardwareBuilder {
            ram: Some(Gib::new(24.0)),
            shared: true,
            apple: true,
            ..HardwareBuilder::default()
        };
        let hw = detected.vram(Gib::new(8.0)).build().unwrap();
        assert!(!hw.is_shared() && !hw.is_apple());
        // A card of up to 16 GiB keeps 1.5 GiB.
        assert_eq!(hw.gpu_pool(), Gib::new(6.5));
    }

    #[test]
    fn parses_the_output_of_the_system_tools() {
        let meminfo = "MemTotal:       65750508 kB\nMemFree:         1234567 kB\n";
        assert_eq!(parse_meminfo(meminfo), Some(Gib::from_kib(65_750_508.0)));
        assert_eq!(parse_meminfo("MemFree: 1 kB\n"), None);

        // Two GPUs of 24564 MiB each.
        assert_eq!(parse_nvidia_smi("24564\n24564\n"), Gib::from_mib(49_128.0));
        assert_eq!(parse_nvidia_smi("command not found\n"), Gib::ZERO);

        let df = "Filesystem 1024-blocks      Used Available Capacity Mounted on\n\
                  /dev/disk3s5  482797652 351012400 115343360    76% /System/Volumes/Data\n";
        assert_eq!(parse_df(df), Some(Gib::from_kib(115_343_360.0)));
        assert_eq!(parse_df("Filesystem\n"), None);

        assert_eq!(parse_bytes("25769803776\r\n"), Some(Gib::new(24.0)));
        assert_eq!(parse_bytes("n/a"), None);
    }

    #[test]
    fn free_disk_measures_the_nearest_existing_folder() {
        if cfg!(windows) {
            return;
        }
        let missing = std::env::temp_dir().join("oracle-missing").join("deeper");
        assert!(free_disk(&missing).is_some_and(|free| free > Gib::ZERO));
        assert!(free_disk(Path::new("relative/missing")).is_some());
    }

    #[test]
    fn amd_vram_sums_the_cards_and_skips_connectors() {
        let drm = crate::fixtures::temp("drm");
        let write = |card: &str, bytes: &str| {
            let dir = drm.join(card).join("device");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("mem_info_vram_total"), bytes).unwrap();
        };
        write("card0", "17163091968\n");
        write("card1", "8589934592\n");
        write("card0-DP-1", "999999999999\n");
        std::fs::create_dir_all(drm.join("card2").join("device")).unwrap();

        let total = amd_vram(&drm);
        std::fs::remove_dir_all(&drm).unwrap();
        assert_eq!(total, Gib::from_bytes(17_163_091_968.0 + 8_589_934_592.0));
        assert_eq!(amd_vram(Path::new("/nonexistent/drm")), Gib::ZERO);
    }
}
