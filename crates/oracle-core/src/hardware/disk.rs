//! The free space of a disk, and the disks that are attached to the machine.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::Gib;
use crate::hardware::tool::{TOOL_LIMIT, output_of};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_output_of_df() {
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
}
