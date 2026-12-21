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

mod disk;
mod linux;
mod macos;
mod tool;

use std::error::Error;
use std::fmt;

use crate::Gib;
use linux::detect_linux;
use macos::detect_macos;

pub use disk::{Mount, disks, free_disk, mount_of};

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
}
