//! Unix key files. Pin the parent directory descriptor across validation and publication.
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use equalflow_pq::SECRET_KEY_LEN;
use rustix::fs::{
    AtFlags, FlockOperation, Mode, OFlags, fchmod, flock, linkat, open, openat, statat, unlinkat,
};
use rustix::process::geteuid;
use zeroize::Zeroizing;

const HEADER: &[u8] = b"EqualFlow/leanSPHINCS/c4474ed4/v1\n";

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

struct Destination<'a> {
    parent: File,
    name: &'a OsStr,
}

impl<'a> Destination<'a> {
    fn open(path: &'a Path, private: bool) -> io::Result<Self> {
        let name = path
            .file_name()
            .ok_or_else(|| invalid("expected a file path"))?;
        let parent_path = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let parent = File::from(open(
            parent_path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        if private {
            let meta = parent.metadata()?;
            if meta.uid() != geteuid().as_raw() || meta.mode() & 0o777 != 0o700 {
                return Err(invalid(
                    "key directory must be owned by the current user and mode 0700",
                ));
            }
        }
        Ok(Self { parent, name })
    }
}

fn require_eof(file: &mut File) -> io::Result<()> {
    if file.read(&mut [0])? != 0 {
        return Err(invalid("unexpected trailing bytes"));
    }
    Ok(())
}

pub fn read_seed(path: &Path) -> io::Result<Zeroizing<[u8; SECRET_KEY_LEN]>> {
    let dest = Destination::open(path, true)?;
    let mut file = File::from(openat(
        &dest.parent,
        dest.name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != geteuid().as_raw() || meta.mode() & 0o077 != 0 {
        return Err(invalid(
            "expected a private regular key file owned by the current user",
        ));
    }
    let mut header = [0; HEADER.len()];
    file.read_exact(&mut header)?;
    if header != HEADER {
        return Err(invalid("unsupported key format or profile"));
    }
    let mut seed = Zeroizing::new([0; SECRET_KEY_LEN]);
    file.read_exact(seed.as_mut())?;
    require_eof(&mut file)?;
    Ok(seed)
}

pub fn read_public<const N: usize>(path: &Path) -> io::Result<[u8; N]> {
    let mut file = File::from(open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    if !file.metadata()?.is_file() {
        return Err(invalid("expected a regular input file"));
    }
    let mut value = [0; N];
    file.read_exact(&mut value)?;
    require_eof(&mut file)?;
    Ok(value)
}

// The temporary hard link and the final name live in the same directory. A reader sees a
// complete file, and simultaneous writers cannot overwrite an existing output.
struct Staged<'a> {
    dest: Destination<'a>,
    tmp: String,
}

impl<'a> Staged<'a> {
    fn write(dest: Destination<'a>, chunks: &[&[u8]]) -> io::Result<Self> {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(io::Error::other)?;
        let tmp = format!(".equalflow-{}", hex::encode(nonce));
        let mut file = File::from(openat(
            &dest.parent,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )?);
        let staged = Self { dest, tmp };
        fchmod(&file, Mode::from_raw_mode(0o600))?;
        for chunk in chunks {
            file.write_all(chunk)?;
        }
        file.sync_all()?;
        Ok(staged)
    }

    fn publish(&self) -> io::Result<()> {
        linkat(
            &self.dest.parent,
            self.tmp.as_str(),
            &self.dest.parent,
            self.dest.name,
            AtFlags::empty(),
        )?;
        Ok(())
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        let _ = unlinkat(&self.dest.parent, self.tmp.as_str(), AtFlags::empty());
    }
}

pub fn write_keypair(
    key: &Path,
    public: &Path,
    seed: &[u8; SECRET_KEY_LEN],
    pk: &[u8],
) -> io::Result<()> {
    let secret = Staged::write(Destination::open(key, true)?, &[HEADER, seed])?;
    let public = Staged::write(Destination::open(public, false)?, &[pk])?;
    let key_dir = secret.dest.parent.metadata()?;
    let pub_dir = public.dest.parent.metadata()?;
    if secret.dest.name == public.dest.name
        && (key_dir.dev(), key_dir.ino()) == (pub_dir.dev(), pub_dir.ino())
    {
        return Err(invalid("key and public key require distinct paths"));
    }
    // Serialize keygen publications to this private directory. Never remove a visible
    // output by pathname: another process may already have replaced that name.
    flock(&secret.dest.parent, FlockOperation::LockExclusive)?;
    match statat(
        &secret.dest.parent,
        secret.dest.name,
        AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        Err(rustix::io::Errno::NOENT) => (),
        Err(err) => return Err(err.into()),
    }
    public.publish()?;
    secret.publish().map_err(|err| {
        io::Error::new(
            err.kind(),
            format!("public key written, private key publication failed: {err}"),
        )
    })
}

pub fn write_signature(path: &Path, sig: &[u8]) -> io::Result<()> {
    Staged::write(Destination::open(path, false)?, &[sig])?.publish()
}
