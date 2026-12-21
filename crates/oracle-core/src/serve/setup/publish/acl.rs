use std::fs::File;
use std::path::Path;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::problem;
use super::{Error, Result};

#[derive(Default, PartialEq, Eq)]
pub(super) struct Acl(Vec<u8>);

#[cfg(target_os = "linux")]
mod native {
    use rustix::fs::{self, XattrFlags};
    use rustix::io::Errno;

    use super::*;

    const POSIX_ACL: &str = "system.posix_acl_access";

    pub(in super::super) fn read(file: &File, path: &Path) -> Result<Acl> {
        let fail = |err: Errno| problem("verify harness settings ACL at", path, &err.into());
        let mut names = vec![0; fs::flistxattr_query(file).map_err(fail)?];
        if !names.is_empty() {
            let len = fs::flistxattr(file, names.as_mut_slice()).map_err(fail)?;
            for name in names[..len].split(|byte| *byte == 0) {
                if (name.starts_with(b"system.")
                    && name != POSIX_ACL.as_bytes()
                    && name != b"system.posix_acl_default")
                    || name == b"security.NTACL"
                {
                    return Err(Error::message(format!(
                        "Cannot verify this filesystem's ACL format at {}",
                        path.display()
                    )));
                }
            }
        }
        let len = match fs::fgetxattr_query(file, POSIX_ACL) {
            Ok(len) => len,
            Err(Errno::NODATA | Errno::NOTSUP) => return Ok(Acl::default()),
            Err(err) => return Err(fail(err)),
        };
        let mut value = vec![0; len];
        let len = fs::fgetxattr(file, POSIX_ACL, value.as_mut_slice()).map_err(fail)?;
        value.truncate(len);
        Ok(Acl(value))
    }

    pub(in super::super) fn copy(_: &File, file: &File, path: &Path, acl: &Acl) -> Result<()> {
        if acl.0.is_empty() {
            clear_inherited(file, path)
        } else {
            fs::fsetxattr(file, POSIX_ACL, &acl.0, XattrFlags::empty())
                .map_err(|err| problem("preserve harness settings ACL at", path, &err.into()))
        }
    }

    pub(in super::super) fn clear_inherited(file: &File, path: &Path) -> Result<()> {
        match fs::fremovexattr(file, POSIX_ACL) {
            Ok(()) | Err(Errno::NODATA | Errno::NOTSUP) => Ok(()),
            Err(err) => Err(problem(
                "clear inherited harness settings ACL at",
                path,
                &err.into(),
            )),
        }
    }

    pub(in super::super) fn private_dir(file: &File, path: &Path) -> Result<()> {
        // A POSIX ACL cannot grant access beyond the 0700 mode's empty mask.
        read(file, path).map(drop)
    }
}

#[cfg(target_os = "macos")]
mod native {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    use super::*;
    use crate::serve::setup::publish::identity;

    fn command(path: &str) -> Command {
        let mut command = Command::new(path);
        command
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        command
    }

    pub(in super::super) fn read(file: &File, path: &Path) -> Result<Acl> {
        let fail = |err| problem("verify harness settings ACL at", path, &err);
        let before = file.metadata().map_err(fail)?;
        // The first row describes the file. The remaining rows are the ordered
        // ACL entries, including inheritance flags.
        let output = command("/bin/ls")
            .args(["-bdlen", "--"])
            .arg(path)
            .output()
            .map_err(fail)?;
        if output.status.success()
            && std::fs::symlink_metadata(path)
                .is_ok_and(|meta| identity(&meta) == identity(&before) && !meta.is_symlink())
            && let Some(separator) = output.stdout.iter().position(|byte| *byte == b'\n')
        {
            return Ok(Acl(output.stdout[separator + 1..].to_vec()));
        }
        Err(Error::message(format!(
            "Could not verify harness settings ACL at {}",
            path.display()
        )))
    }

    pub(in super::super) fn copy(source: &File, file: &File, path: &Path, _: &Acl) -> Result<()> {
        let fail = |err| problem("preserve harness settings ACL at", path, &err);
        // Darwin cp -p preserves ordered ACLs and fails if copying them fails,
        // unlike ls, which may omit an ACL it cannot inspect. -N skips file flags.
        // Use already-open descriptors, not replaceable names.
        let input = source.try_clone().map_err(fail)?;
        let output = file.try_clone().map_err(fail)?;
        let status = command("/bin/cp")
            .stdin(Stdio::from(input))
            .stdout(Stdio::from(output))
            .args(["-pN", "/dev/fd/0", "/dev/fd/1"])
            .status()
            .map_err(fail)?;
        if status.success() {
            file.set_len(0).map_err(fail)
        } else {
            Err(Error::message(format!(
                "Could not preserve harness settings ACL at {}",
                path.display()
            )))
        }
    }

    pub(in super::super) fn clear_inherited(_: &File, _: &Path) -> Result<()> {
        // private_dir removes inherited ACLs before any file is created.
        Ok(())
    }

    pub(in super::super) fn private_dir(file: &File, path: &Path) -> Result<()> {
        let fail = |err| {
            problem(
                "secure the private harness staging directory at",
                path,
                &err,
            )
        };
        let dir = file.try_clone().map_err(fail)?;
        let status = command("/bin/chmod")
            .stdin(Stdio::from(dir))
            .args(["-N", "/dev/fd/0"])
            .status()
            .map_err(fail)?;
        if status.success() && read(file, path)?.0.is_empty() {
            Ok(())
        } else {
            Err(Error::message(format!(
                "Cannot remove inherited ACLs from private harness staging directory {}",
                path.display()
            )))
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod native {
    use super::*;

    fn unsupported() -> Error {
        Error::message("Cannot verify harness file ACLs on this platform")
    }

    pub(in super::super) fn read(_: &File, _: &Path) -> Result<Acl> {
        Err(unsupported())
    }
    pub(in super::super) fn copy(_: &File, _: &File, _: &Path, _: &Acl) -> Result<()> {
        Err(unsupported())
    }
    pub(in super::super) fn clear_inherited(_: &File, _: &Path) -> Result<()> {
        Err(unsupported())
    }
    pub(in super::super) fn private_dir(_: &File, _: &Path) -> Result<()> {
        Err(unsupported())
    }
}

pub(super) use native::{clear_inherited, copy, private_dir, read};
