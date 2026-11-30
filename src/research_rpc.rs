//! Local research RPC. One Unix stream owns one session and its evidence.

mod protocol;
mod session;
mod work;

use anyhow::{Context, Result, ensure};
use clap::Args;
use std::{
    fs::{self, DirBuilder, File},
    io::{self, Read},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, PermissionsExt},
        net::UnixListener,
    },
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicUsize, Ordering}},
    thread,
};

const MAX_SESSIONS: usize = 8;

#[derive(Args)]
pub(crate) struct Options {
    /// Socket path in an existing directory accessible only to this user.
    #[arg(long)]
    socket: PathBuf,
    /// New directory for evidence. Each connection owns a private subdirectory.
    #[arg(long)]
    session_root: PathBuf,
}

pub(crate) fn run(options: Options) -> Result<bool> {
    let name = options.socket.file_name().context("socket path needs a file name")?;
    let parent = options.socket.parent().filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new(".")).canonicalize()?;
    let parent_metadata = parent.metadata()?;
    // SAFETY: geteuid takes no pointers and does not change Rust state.
    let uid = unsafe { libc::geteuid() };
    ensure!(parent_metadata.is_dir() && parent_metadata.uid() == uid
        && parent_metadata.mode() & 0o077 == 0, "socket parent must be a private directory owned by this user");
    let socket = parent.join(name);
    let root = PrivateDirectory::create(options.session_root)?;
    let root_path = Arc::new(root.0.canonicalize()?);
    let listener = UnixListener::bind(&socket).context("bind local research socket")?;
    let _socket_guard = SocketGuard::new(socket.clone())?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;

    let active = Arc::new(AtomicUsize::new(0));
    for peer in listener.incoming() {
        let mut peer = peer?;
        if active.load(Ordering::Relaxed) >= MAX_SESSIONS {
            let _ = session::send(&mut peer, &protocol::error(None, -32003, "server_busy", "session limit reached"));
            continue;
        }
        active.fetch_add(1, Ordering::Relaxed);
        let slot = Slot(Arc::clone(&active));
        let root_path = Arc::clone(&root_path);
        thread::Builder::new().name("research-rpc-session".into()).spawn(move || {
            let _slot = slot;
            let _ = session::serve(peer, &root_path);
        }).context("start research session")?;
    }
    Ok(true)
}

struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct SocketGuard {
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl SocketGuard {
    fn new(path: PathBuf) -> io::Result<Self> {
        let meta = fs::symlink_metadata(&path)?;
        Ok(Self { path, device: meta.dev(), inode: meta.ino() })
    }
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path).is_ok_and(|m| m.dev() == self.device && m.ino() == self.inode) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

struct PrivateDirectory(PathBuf);

impl PrivateDirectory {
    fn create(path: PathBuf) -> io::Result<Self> {
        DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn token() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let mut result = String::with_capacity(32);
    const HEX: &[u8] = b"0123456789abcdef";
    for byte in bytes {
        result.push(HEX[(byte >> 4) as usize] as char);
        result.push(HEX[(byte & 15) as usize] as char);
    }
    Ok(result)
}
