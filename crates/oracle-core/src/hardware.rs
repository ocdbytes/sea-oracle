//! The memory and disk of a machine, and their detection.
//!
//! A machine has one of three memory layouts:
//!
//! - A GPU with its own memory, next to the system RAM.
//! - One pool that CPU and GPU share, as on Apple Silicon.
//! - No GPU, or a GPU whose memory is not above its reserve. The model then
//!   runs from system RAM.
//!
//! [`Hardware::detect`] probes the machine and returns a [`HardwareBuilder`].
//! The caller can replace any detected value before it builds the
//! [`Hardware`], for example with values from the command line.
//!
//! Detection runs system tools and parses their output. Each parser is a
//! separate function, so it is tested with sample output and does not need
//! the tool or the operating system.

use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
/// The longest time that a system tool may run. Without a limit, a `df` on
/// a network disk that does not answer never ends.
const TOOL_LIMIT: Duration = Duration::from_secs(10);

/// The error returned when a [`Hardware`] cannot be built.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// | Linux | `/proc/meminfo` | `nvidia-smi` for NVIDIA, sysfs for AMD |
    ///
    /// A value that cannot be detected stays unset, and the caller must
    /// supply it. Intel GPUs are not detected.
    pub fn detect() -> HardwareBuilder {
        if cfg!(target_os = "macos") {
            detect_macos()
        } else {
            detect_linux()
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

    /// Returns true when the machine has no usable GPU memory and no shared
    /// pool.
    ///
    /// A GPU whose memory is not above its reserve counts as no GPU. A model
    /// then runs on the CPU from system RAM.
    pub fn is_cpu_only(&self) -> bool {
        !self.shared && self.gpu_pool() == Gib::ZERO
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

    /// Returns the system RAM a model can use in addition to
    /// [`Self::gpu_pool`].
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
    /// The memory of each GPU. The default reserve is that of each card.
    cards: Vec<Gib>,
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
        // A total that is given is taken as one card.
        self.cards = vec![vram];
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
        let cards: &[Gib] = if self.shared { &[] } else { &self.cards };
        let vram = cards.iter().fold(Gib::ZERO, |sum, card| sum + *card);
        // Each card keeps its own reserve (section 12.3).
        let gpu_default = cards
            .iter()
            .filter(|card| **card > Gib::ZERO)
            .map(|card| {
                if *card <= SMALL_CARD {
                    VRAM_RESERVE_SMALL
                } else {
                    VRAM_RESERVE_LARGE
                }
            })
            .fold(Gib::ZERO, |sum, reserve| sum + reserve);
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

/// Runs a command and returns its standard output, or `None` when it fails
/// or does not end within `limit`. The command is then killed.
fn output_of<S: AsRef<OsStr>>(program: &str, args: &[S], limit: Duration) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A thread reads the output, so that a full pipe cannot block the child.
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < limit => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                // Not waited for: a tool that hangs in a system call can
                // outlive the signal.
                let _ = child.kill();
                return None;
            }
        }
    };
    let bytes = reader.join().ok()?.ok()?;
    status
        .success()
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// Parses a number of bytes, as printed by `sysctl -n`.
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
/// The output has one line per GPU with its memory in MiB. Returns the
/// memory of each GPU.
fn parse_nvidia_smi(text: &str) -> Vec<Gib> {
    text.lines()
        .filter_map(|line| line.trim().parse::<f64>().ok())
        .map(Gib::from_mib)
        .collect()
}

/// Runs `df -P -k` for the disk that holds `path`, and returns its output.
///
/// `path` need not exist yet: the nearest folder above it that exists is
/// measured.
///
/// The path follows `--`, so that a relative path that starts with `-` is
/// not read as an option. It is passed as it is, and not as text, so that a
/// path that is not UTF-8 names the same folder.
fn df(path: &Path) -> Option<String> {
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
    let option = OsStr::new;
    output_of(
        "df",
        &[
            option("-P"),
            option("-k"),
            option("--"),
            existing.as_os_str(),
        ],
        TOOL_LIMIT,
    )
}

/// Returns the free space of the disk that holds `path`.
///
/// `path` need not exist yet. Returns `None` when the space cannot be found.
#[must_use]
pub fn free_disk(path: &Path) -> Option<Gib> {
    df(path).and_then(|text| parse_df(&text))
}

/// Parses the output of `df -P -k PATH` and returns the available space.
///
/// The output has a header line, then one line with the columns filesystem,
/// blocks, used, available, capacity and mount point, with the sizes in KiB.
/// The name of a file system can hold spaces, so the available space is
/// found from the capacity in percent, which follows it.
fn parse_df(text: &str) -> Option<Gib> {
    let (sizes, _) = text.lines().nth(1)?.split_once("% ")?;
    let available = sizes.split_whitespace().rev().nth(1)?;
    available.parse().ok().map(Gib::from_kib)
}

/// Parses the output of `df -P -k PATH` and returns the mount point, which
/// follows the capacity in percent.
fn parse_df_point(text: &str) -> Option<&str> {
    let (_, point) = text.lines().nth(1)?.split_once("% ")?;
    Some(point.trim())
}

/// The folders where an operating system mounts the disks that a user
/// attaches: `/Volumes` on macOS, the others on Linux.
const DISK_FOLDERS: [&str; 4] = ["/Volumes", "/media", "/run/media", "/mnt"];

/// A file system that is mounted on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    device: String,
    point: PathBuf,
    kind: String,
    read_only: bool,
}

impl Mount {
    /// Returns the folder where the file system is mounted.
    pub fn point(&self) -> &Path {
        &self.point
    }

    /// Returns the type of the file system as the operating system names
    /// it, such as `exfat` or `apfs`.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// Returns the name of the disk, which is the last part of its mount
    /// point.
    pub fn name(&self) -> String {
        self.point
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Returns the size of the largest file that the file system can hold,
    /// or `None` when it has no limit that a model file reaches.
    ///
    /// A FAT file system stores the size of a file in 32 bits, so a file
    /// has at most 4 GiB less one byte. macOS names FAT `msdos`, and Linux
    /// names it `vfat`.
    pub fn file_limit(&self) -> Option<u64> {
        matches!(self.kind.as_str(), "msdos" | "vfat").then_some(u64::from(u32::MAX))
    }

    /// Returns true for a file system on a device that can be written and
    /// is mounted below one of [`DISK_FOLDERS`].
    fn is_attached_disk(&self) -> bool {
        self.device.starts_with("/dev/")
            && !self.read_only
            && DISK_FOLDERS
                .iter()
                .any(|folder| self.point.starts_with(folder) && self.point != Path::new(folder))
    }
}

/// Parses the output of `mount` on macOS.
///
/// A line is `DEVICE on POINT (KIND, OPTION, ...)`.
fn parse_mount(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (device, rest) = line.split_once(" on ")?;
            let (point, options) = rest.rsplit_once(" (")?;
            let mut options = options.trim_end_matches(')').split(", ");
            Some(Mount {
                device: device.to_owned(),
                point: PathBuf::from(point),
                kind: options.next()?.to_owned(),
                read_only: options.any(|option| option == "read-only"),
            })
        })
        .collect()
}

/// Parses `/proc/mounts` of Linux.
///
/// A line is `DEVICE POINT KIND OPTIONS 0 0`. A space, a tab, a newline and
/// a backslash in a name are written as `\040`, `\011`, `\012` and `\134`.
fn parse_proc_mounts(text: &str) -> Vec<Mount> {
    let name = |field: &str| {
        [
            ("\\040", " "),
            ("\\011", "\t"),
            ("\\012", "\n"),
            ("\\134", "\\"),
        ]
        .iter()
        .fold(field.to_owned(), |name, (code, character)| {
            name.replace(code, character)
        })
    };
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            Some(Mount {
                device: name(fields.next()?),
                point: PathBuf::from(name(fields.next()?)),
                kind: fields.next()?.to_owned(),
                read_only: fields.next()?.split(',').any(|option| option == "ro"),
            })
        })
        .collect()
}

/// Returns the file systems that are mounted on this machine, or none when
/// they cannot be read.
fn mounts() -> Vec<Mount> {
    if cfg!(target_os = "macos") {
        output_of::<&str>("mount", &[], TOOL_LIMIT).map_or_else(Vec::new, |text| parse_mount(&text))
    } else {
        std::fs::read_to_string("/proc/mounts")
            .map_or_else(|_| Vec::new(), |text| parse_proc_mounts(&text))
    }
}

/// Returns the disks that are attached to this machine and can be written.
///
/// A disk is a file system on a device that is mounted where the operating
/// system mounts attached disks: below `/Volumes` on macOS, and below
/// `/media`, `/run/media` or `/mnt` on Linux. A second internal disk that is
/// mounted there counts too. A network share does not.
#[must_use]
pub fn disks() -> Vec<Mount> {
    mounts()
        .into_iter()
        .filter(Mount::is_attached_disk)
        .collect()
}

/// Returns the file system that holds `path`, or `None` when it cannot be
/// found.
///
/// `path` need not exist yet.
#[must_use]
pub fn mount_of(path: &Path) -> Option<Mount> {
    let text = df(path)?;
    mount_at(mounts(), Path::new(parse_df_point(&text)?))
}

/// Returns the file system that is visible at the mount point `point`.
///
/// A point can be listed twice, for example by `autofs` and then by the
/// file system that it mounted. The last entry is the visible one.
fn mount_at(mounts: Vec<Mount>, point: &Path) -> Option<Mount> {
    mounts.into_iter().rfind(|mount| mount.point == point)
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

/// Probes a Mac: its processor, its memory and its free disk space.
fn detect_macos() -> HardwareBuilder {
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

/// Probes a Linux machine: its memory, its GPUs and its free disk space.
fn detect_linux() -> HardwareBuilder {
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
    fn a_gpu_without_usable_memory_is_cpu_only() {
        let card = |vram: f64| Hardware::builder().ram(Gib::new(32.0)).vram(Gib::new(vram));
        // The default reserve of 1.5 GiB leaves nothing of these cards.
        for vram in [0.5, 1.5] {
            let hw = card(vram).build().unwrap();
            assert!(hw.is_cpu_only(), "{vram} GiB");
            assert_eq!(hw.ram_pool(), Gib::new(26.0));
        }
        assert!(!card(2.0).build().unwrap().is_cpu_only());
        let hw = card(0.5).gpu_reserve(Gib::new(0.25)).build().unwrap();
        assert!(!hw.is_cpu_only());
    }

    #[test]
    fn a_card_of_exactly_16_gib_keeps_the_reserve_of_a_small_card() {
        let reserve = |vram: f64| {
            let builder = Hardware::builder().ram(Gib::new(32.0)).vram(Gib::new(vram));
            builder.build().unwrap().gpu_reserve()
        };
        assert_eq!(reserve(16.0), Gib::new(1.5));
        assert_eq!(reserve(16.5), Gib::new(1.0));
    }

    #[test]
    fn each_card_keeps_its_own_reserve() {
        let cards = |cards: &[f64]| HardwareBuilder {
            ram: Some(Gib::new(64.0)),
            cards: cards.iter().map(|gib| Gib::new(*gib)).collect(),
            ..HardwareBuilder::default()
        };
        // Two cards of 12 GiB: 1.5 GiB each, and not 1 GiB for 24 GiB.
        let two = cards(&[12.0, 12.0]).build().unwrap();
        assert_eq!(
            (two.vram(), two.gpu_reserve()),
            (Gib::new(24.0), Gib::new(3.0))
        );
        let mixed = cards(&[8.0, 24.0]).build().unwrap();
        assert_eq!(mixed.gpu_reserve(), Gib::new(2.5));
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
        let card = Gib::from_mib(24_564.0);
        assert_eq!(parse_nvidia_smi("24564\n24564\n"), [card, card]);
        assert!(parse_nvidia_smi("command not found\n").is_empty());

        let df = "Filesystem 1024-blocks      Used Available Capacity Mounted on\n\
                  /dev/disk3s5  482797652 351012400 115343360    76% /System/Volumes/Data\n";
        assert_eq!(parse_df(df), Some(Gib::from_kib(115_343_360.0)));
        assert_eq!(parse_df("Filesystem\n"), None);
        assert_eq!(parse_df_point(df), Some("/System/Volumes/Data"));
        let spaced = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                      /dev/disk4s2 100 40 60 40%    /Volumes/My Disk\n";
        assert_eq!(parse_df_point(spaced), Some("/Volumes/My Disk"));
        assert_eq!(parse_df_point("Filesystem\n"), None);
        let share = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                     //u@nas/My Share 1000000 400000 600000 40% /Volumes/My Share\n";
        assert_eq!(parse_df(share), Some(Gib::from_kib(600_000.0)));
        assert_eq!(parse_df_point(share), Some("/Volumes/My Share"));

        assert_eq!(parse_bytes("25769803776\n"), Some(Gib::new(24.0)));
        assert_eq!(parse_bytes("n/a"), None);
    }

    #[test]
    fn a_tool_is_stopped_at_the_time_limit() {
        let started = Instant::now();
        assert_eq!(
            output_of("sleep", &["30"], Duration::from_millis(100)),
            None
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(
            output_of("echo", &["read"], TOOL_LIMIT),
            Some("read\n".to_owned())
        );
        assert_eq!(output_of::<&str>("false", &[], TOOL_LIMIT), None);
        let large = output_of("sh", &["-c", "head -c 300000 /dev/zero"], TOOL_LIMIT);
        assert_eq!(large.map(|text| text.len()), Some(300_000));
    }

    #[test]
    fn free_disk_measures_the_nearest_existing_folder() {
        let missing = std::env::temp_dir().join("oracle-missing").join("deeper");
        assert!(free_disk(&missing).is_some_and(|free| free > Gib::ZERO));
        assert!(free_disk(Path::new("relative/missing")).is_some());
    }

    #[test]
    fn the_attached_disks_are_found_in_the_mounts_of_macos() {
        let text = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)\n\
                    /dev/disk3s5 on /System/Volumes/Data (apfs, local, journaled, nobrowse)\n\
                    map auto_home on /System/Volumes/Data/home (autofs, automounted, nobrowse)\n\
                    /dev/disk4s2 on /Volumes/My Disk (exfat, local, nodev, nosuid, noowners)\n\
                    /dev/disk5s1 on /Volumes/STICK (msdos, local, nodev, nosuid, noowners)\n\
                    /dev/disk6s1 on /Volumes/Installer (hfs, local, nodev, read-only, noowners)\n\
                    //u@nas/share on /Volumes/share (smbfs, nodev, nosuid, mounted by u)\n";
        let mounts = parse_mount(text);
        assert_eq!(mounts.len(), 7);
        let disks: Vec<&Mount> = mounts.iter().filter(|m| m.is_attached_disk()).collect();
        let found: Vec<(String, &str, Option<u64>)> = disks
            .iter()
            .map(|disk| (disk.name(), disk.kind(), disk.file_limit()))
            .collect();
        assert_eq!(
            found,
            [
                ("My Disk".to_owned(), "exfat", None),
                (
                    "STICK".to_owned(),
                    "msdos",
                    Some(4 * 1024 * 1024 * 1024 - 1)
                ),
            ]
        );
        assert_eq!(disks[0].point(), Path::new("/Volumes/My Disk"));
    }

    #[test]
    fn the_attached_disks_are_found_in_the_mounts_of_linux() {
        let text = "/dev/nvme0n1p2 / ext4 rw,relatime 0 0\n\
                    tmpfs /run tmpfs rw,nosuid,nodev 0 0\n\
                    /dev/sdb1 /media/u/My\\040Disk exfat rw,nosuid,nodev,relatime 0 0\n\
                    /dev/sdc1 /run/media/u/STICK vfat rw,nosuid,nodev 0 0\n\
                    /dev/sdd1 /mnt ext4 rw,relatime 0 0\n\
                    /dev/sde1 /mnt/data ext4 rw,relatime 0 0\n\
                    /dev/sr0 /media/u/CD iso9660 ro,nosuid,nodev 0 0\n\
                    nas:/export /mnt/nas nfs4 rw,relatime 0 0\n";
        let mounts = parse_proc_mounts(text);
        assert_eq!(mounts.len(), 8);
        let found: Vec<(String, &str, bool)> = mounts
            .iter()
            .filter(|mount| mount.is_attached_disk())
            .map(|disk| (disk.name(), disk.kind(), disk.file_limit().is_some()))
            .collect();
        assert_eq!(
            found,
            [
                ("My Disk".to_owned(), "exfat", false),
                ("STICK".to_owned(), "vfat", true),
                ("data".to_owned(), "ext4", false),
            ]
        );
    }

    #[test]
    fn the_file_system_of_a_folder_is_found() {
        let missing = std::env::temp_dir().join("oracle-missing").join("deeper");
        let mount = mount_of(&missing).unwrap();
        assert!(mount.point().is_absolute() && !mount.kind().is_empty());
    }

    #[test]
    fn the_last_mount_of_a_point_is_the_visible_one() {
        let linux = "systemd-1 /boot/efi autofs rw,relatime 0 0\n\
                     /dev/nvme0n1p1 /boot/efi vfat rw,relatime 0 0\n\
                     /dev/nvme0n1p2 / ext4 rw,relatime 0 0\n";
        let mount = mount_at(parse_proc_mounts(linux), Path::new("/boot/efi")).unwrap();
        assert_eq!(mount.kind(), "vfat");

        let macos = "map -hosts on /net/disk (autofs, nosuid, automounted, nobrowse)\n\
                     /dev/disk5s1 on /net/disk (msdos, local, nodev, nosuid)\n";
        let mount = mount_at(parse_mount(macos), Path::new("/net/disk")).unwrap();
        assert_eq!(mount.kind(), "msdos");
        assert_eq!(mount_at(parse_mount(macos), Path::new("/net")), None);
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
