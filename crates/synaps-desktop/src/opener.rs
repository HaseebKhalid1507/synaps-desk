//! External opens (file-viewer DESIGN §7.8, D4): one policy for every
//! open outside the desk, wire or local.
//!
//! - [`sniff`]: what a document is, by its validated content: a `%PDF-`
//!   header, a raster whose header decodes, or UTF-8 text with no NUL
//!   (HTML, Markdown or plain text by its name, inert `.txt` otherwise).
//!   The desk picks the suffix; a name's own extension only ever narrows
//!   (one on [`NEVER`] is refused whatever its content).
//! - [`wire`]: only a complete write or projection whose bytes are kept
//!   is the file. A read's lines, a part or an excerpt never are.
//! - [`local`]: a file on this machine opens in place only if it is a
//!   regular file (no link), its extension is on the allowlist and its
//!   content agrees.
//! - [`Temps`]: this instance's copies, in a directory of its own under
//!   the desk's cache, made fresh and private (Unix 0700, owned by the
//!   user, no link; Windows a user-only DACL), locked while it lives. Each
//!   copy is created exclusively and private (`recall::create_private`:
//!   `O_CREAT | O_EXCL`, 0600, which follows no link; Windows
//!   `CREATE_NEW` and the DACL), its name sanitised, random and the
//!   desk's suffix. All instances' copies stay under [`TEMP_MAX`]: past
//!   it, the instance deletes its own oldest past [`TEMP_MIN_AGE`], else
//!   refuses. Each copy is one transaction across instances: under the
//!   root's admission lock ([`ADMIT`], every instance's), what's on disk
//!   is measured afresh (after each deletion too), room made, and the
//!   copy written whole before the next instance may measure.
//! - [`sweep`]: at an instance's first open, other instances' directories
//!   with no live lock and over [`SWEEP_AGE`] old lose the desk's own
//!   files, then go; under the admission lock too.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use crate::wirefiles::{Completeness, Content, Kind, Version};

/// What all instances' copies may hold on disk.
pub(crate) const TEMP_MAX: u64 = 256 << 20;
/// A copy younger than this is never deleted for room: a slow app may
/// still be reading it.
pub(crate) const TEMP_MIN_AGE: Duration = Duration::from_secs(10 * 60);
/// The sweep leaves a directory younger than this.
pub(crate) const SWEEP_AGE: Duration = Duration::from_secs(60 * 60);
/// The most of a local file read to check its content.
#[cfg_attr(not(test), expect(dead_code, reason = "P2e: a local original's open in place (DESIGN §7.8), its policy gated here"))]
pub(crate) const LOCAL_CHECK_MAX: u64 = 64 << 20;
/// A copy's name's sanitised part, at most.
const NAME_MAX: usize = 64;
/// An instance's lock file, in its directory.
const LOCK: &str = "instance.lock";
/// The root's admission lock: held by an instance from measuring what all
/// copies hold to its copy written (or a sweep's deletions).
const ADMIT: &str = "admit.lock";
/// An instance directory's name: this, the pid, 8 hex digits.
const DIR_PREFIX: &str = "i-";

/// Extensions never opened outside the desk: executables, scripts,
/// launchers, shortcuts and SVG (a browser runs its scripts).
pub(crate) const NEVER: &[&str] = &[
    "app", "appimage", "apk", "bash", "bat", "cmd", "com", "command", "cpl", "csh", "deb", "desktop", "dmg", "exe", "fish", "hta", "inf",
    "jar", "js", "jse", "ksh", "lnk", "msi", "pif", "pkg", "pl", "ps1", "psm1", "py", "pyw", "rb", "reg", "rpm", "scr", "sh", "svg",
    "svgz", "url", "vbs", "webloc",
];

/// The words beside `Open active HTML in browser`.
pub(crate) const HTML_WARNING: &str = "Runs its scripts and may load from the network.";
/// And for a copy of the wire's bytes.
pub(crate) const HTML_WIRE: &str = "Files it links to aren't included.";
/// And for a local original.
pub(crate) const HTML_LOCAL: &str = "Opens the file on this machine; it may load files next to it.";

/// What an eligible document is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Type {
    Pdf,
    Png,
    Jpeg,
    Gif,
    Webp,
    Html,
    Text,
    Markdown,
}

const TYPES: [Type; 8] = [Type::Pdf, Type::Png, Type::Jpeg, Type::Gif, Type::Webp, Type::Html, Type::Text, Type::Markdown];

impl Type {
    /// The suffix the desk gives its copy.
    pub(crate) fn suffix(self) -> &'static str {
        match self {
            Type::Pdf => "pdf",
            Type::Png => "png",
            Type::Jpeg => "jpg",
            Type::Gif => "gif",
            Type::Webp => "webp",
            Type::Html => "html",
            Type::Text => "txt",
            Type::Markdown => "md",
        }
    }

    /// The extensions a local original of it may have (the allowlist).
    #[cfg_attr(not(test), expect(dead_code, reason = "P2e: a local original's open in place (DESIGN §7.8), its policy gated here"))]
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Type::Pdf => &["pdf"],
            Type::Png => &["png"],
            Type::Jpeg => &["jpg", "jpeg"],
            Type::Gif => &["gif"],
            Type::Webp => &["webp"],
            Type::Html => &["html", "htm"],
            Type::Text => &["txt"],
            Type::Markdown => &["md", "markdown"],
        }
    }
}

/// The action that opens a file named `name` outside, and the words beside
/// it (`local`: the original, in place; else a copy of the wire's bytes).
pub(crate) fn action(name: &str, local: bool) -> (&'static str, Option<String>) {
    if matches!(extension(name).as_deref(), Some("html" | "htm")) {
        let more = if local { HTML_LOCAL } else { HTML_WIRE };
        ("Open in browser…", Some(format!("{HTML_WARNING} {more}")))
    } else {
        ("Open outside", None)
    }
}

/// Why something isn't opened outside the desk.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "P2e: a local original's open in place (DESIGN §7.8), its policy gated here"))]
pub(crate) enum Refused {
    /// Its extension is on [`NEVER`].
    Never(String),
    /// Not on the allowlist (a local original's extension).
    NotAllowed(String),
    /// Neither a raster, a PDF nor text.
    Binary,
    /// A read's lines, a part or an excerpt: not the file.
    NotTheFile,
    /// Its bytes aren't kept.
    NotKept,
    /// A local path that isn't a regular file (a link, a folder).
    NotAFile,
    /// A local original whose content isn't its extension's type.
    Disagrees(Type),
    /// A local original over [`LOCAL_CHECK_MAX`].
    Large,
    /// No room under [`TEMP_MAX`].
    NoRoom,
    /// The file system said no.
    Io(String),
}

impl Refused {
    /// The line the tab says.
    pub(crate) fn words(&self) -> String {
        match self {
            Refused::Never(e) => format!("not opened outside: .{e} files can run"),
            Refused::NotAllowed(e) => format!("not opened outside: .{e} isn't a type the desk opens"),
            Refused::Binary => "not opened outside: unknown binary content".into(),
            Refused::NotTheFile => "not opened outside: only lines of the file are here, not the file".into(),
            Refused::NotKept => "not opened outside: its bytes aren't kept".into(),
            Refused::NotAFile => "not opened outside: not a regular file".into(),
            Refused::Disagrees(t) => format!("not opened outside: its content is {}, not its extension's", t.suffix()),
            Refused::Large => "not opened outside: too large to check".into(),
            Refused::NoRoom => format!("not opened outside: temporary copies are full ({} MiB)", TEMP_MAX >> 20),
            Refused::Io(e) => format!("not opened outside: {e}"),
        }
    }
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Self {
        Refused::Io(e.to_string())
    }
}

/// The lowercase extension of `name`'s last part (none for `.bashrc`).
pub(crate) fn extension(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    base.rsplit_once('.').filter(|(stem, e)| !stem.is_empty() && !e.is_empty()).map(|(_, e)| e.to_ascii_lowercase())
}

/// What `bytes` (named `name`) are, by their content ([`Type`]).
pub(crate) fn sniff(name: &str, bytes: &[u8]) -> Result<Type, Refused> {
    let ext = extension(name);
    if let Some(e) = ext.as_deref().filter(|e| NEVER.contains(e)) {
        return Err(Refused::Never(e.into()));
    }
    if bytes.starts_with(b"%PDF-") {
        return Ok(Type::Pdf);
    }
    if let Some(t) = raster(bytes) {
        return Ok(t);
    }
    if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        return Ok(match ext.as_deref() {
            Some("html" | "htm") => Type::Html,
            Some("md" | "markdown") => Type::Markdown,
            _ => Type::Text,
        });
    }
    Err(Refused::Binary)
}

/// A raster by its signature whose header decodes to a size.
fn raster(bytes: &[u8]) -> Option<Type> {
    use image::ImageFormat;
    let (t, format) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        (Type::Png, ImageFormat::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        (Type::Jpeg, ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        (Type::Gif, ImageFormat::Gif)
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        (Type::Webp, ImageFormat::WebP)
    } else {
        return None;
    };
    let size = image::ImageReader::with_format(io::Cursor::new(bytes), format).into_dimensions().ok()?;
    (size.0 > 0 && size.1 > 0).then_some(t)
}

/// Whether version `v`'s bytes are the file (complete, a write, a
/// projection or a document, kept; a message's text or a retained output
/// is no file: no external open, `retained-output.md` §9).
pub(crate) fn wire(v: &Version) -> Result<(), Refused> {
    if matches!(v.kind, Kind::ReadSnapshot | Kind::Message | Kind::Output) || v.completeness != Completeness::Complete {
        return Err(Refused::NotTheFile);
    }
    match v.content {
        Content::Kept(_) | Content::Empty => Ok(()),
        _ => Err(Refused::NotKept),
    }
}

/// What goes with the action for version `v`: a projection's caveat.
pub(crate) fn caveat(v: &Version) -> Option<String> {
    (v.kind == Kind::EditProjection).then(|| {
        let edits = v.chain.len().saturating_sub(1);
        let s = if edits == 1 { "" } else { "s" };
        format!("opens the reconstruction from the agent's write and {edits} edit{s}; disk state unverified")
    })
}

/// Whether the file at `path` on this machine may open in place: its type.
#[cfg_attr(not(test), expect(dead_code, reason = "P2e: a local original's open in place (DESIGN §7.8), its policy gated here"))]
pub(crate) fn local(path: &Path) -> Result<Type, Refused> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() {
        return Err(Refused::NotAFile);
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = extension(&name).unwrap_or_default();
    if NEVER.contains(&ext.as_str()) {
        return Err(Refused::Never(ext));
    }
    let Some(want) = TYPES.into_iter().find(|t| t.extensions().contains(&ext.as_str())) else {
        return Err(Refused::NotAllowed(ext));
    };
    if meta.len() > LOCAL_CHECK_MAX {
        return Err(Refused::Large);
    }
    let f = open_no_link(path)?;
    let opened = f.metadata()?;
    if !opened.file_type().is_file() {
        return Err(Refused::NotAFile);
    }
    let bytes = read_most(&f, LOCAL_CHECK_MAX)?;
    match sniff(&name, &bytes)? {
        got if got == want => Ok(want),
        got => Err(Refused::Disagrees(got)),
    }
}

/// What `r` holds, if no more than `max` (a file grown since its size was
/// read is still bounded).
#[cfg_attr(not(test), expect(dead_code, reason = "P2e: a local original's open in place (DESIGN §7.8), its policy gated here"))]
fn read_most(r: impl Read, max: u64) -> Result<Vec<u8>, Refused> {
    let mut bytes = Vec::new();
    r.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(Refused::Large);
    }
    Ok(bytes)
}

/// `path` opened to read, never through a link at its end.
fn open_no_link(path: &Path) -> io::Result<File> {
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW);
    #[cfg(windows)]
    {
        // FILE_FLAG_OPEN_REPARSE_POINT: the link itself, refused below.
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut o, 0x0020_0000);
    }
    let f = o.open(path)?;
    if f.metadata()?.file_type().is_symlink() {
        return Err(io::Error::other("a link"));
    }
    Ok(f)
}

/// The desk's cache folder for copies: `<cache>/synaps-desktop/open`.
pub(crate) fn root() -> Option<PathBuf> {
    root_in(|k| std::env::var_os(k))
}

pub(crate) fn root_in(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let abs = |k: &str| var(k).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(windows) {
        abs("LOCALAPPDATA")?.join("synaps-desktop").join("cache")
    } else if cfg!(target_os = "macos") {
        abs("HOME")?.join("Library").join("Caches").join("synaps-desktop")
    } else {
        abs("XDG_CACHE_HOME").or_else(|| abs("HOME").map(|h| h.join(".cache")))?.join("synaps-desktop")
    };
    Some(base.join("open"))
}

/// 32 random bits (names; uniqueness is `O_EXCL`'s).
fn random() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    static N: AtomicU64 = AtomicU64::new(0);
    let mut h = std::hash::RandomState::new().build_hasher();
    h.write_u64(N.fetch_add(1, Ordering::Relaxed));
    h.write_u32(std::process::id());
    h.write_u128(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    h.finish() as u32
}

/// A copy's name: `name`'s stem sanitised (ASCII letters, digits and
/// `.-_`, no leading dot, at most [`NAME_MAX`]), `r` in 8 hex digits, and
/// `t`'s suffix.
pub(crate) fn file_name(name: &str, t: Type, r: u32) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = base.rsplit_once('.').map_or(base, |(s, _)| if s.is_empty() { base } else { s });
    let kept: String = stem.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).collect();
    let mut s: String = kept.trim_start_matches('.').chars().take(NAME_MAX).collect();
    if s.is_empty() {
        s.push_str("file");
    }
    format!("{s}-{r:08x}.{}", t.suffix())
}

/// Whether `name` is a copy's ([`file_name`]): what the sweep may delete.
pub(crate) fn ours(name: &str) -> bool {
    let Some((rest, suffix)) = name.rsplit_once('.') else { return false };
    let Some((stem, hex)) = rest.rsplit_once('-') else { return false };
    TYPES.iter().any(|t| t.suffix() == suffix)
        && hex.len() == 8
        && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && (1..=NAME_MAX).contains(&stem.len())
        && !stem.starts_with('.')
        && stem.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// A new directory at `path`, this user's only.
fn create_private_dir(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::recall::win::create_private_dir(path)
    }
    #[cfg(not(windows))]
    {
        let mut b = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(path)
    }
}

/// `path` is a real directory (no link) of this user's, private.
pub(crate) fn check_private_dir(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_dir() {
        return Err(io::Error::other(format!("{} isn't a folder", path.display())));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::other(format!("{} isn't this user's", path.display())));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(io::Error::other(format!("{} is open to others", path.display())));
        }
    }
    // Its owner and DACL, through a handle to it.
    #[cfg(windows)]
    crate::recall::win::check_private_dir(path)?;
    Ok(())
}

/// `path`, a regular file (no link), opened and locked (waiting for the
/// lock). Made private if missing.
fn locked(path: &Path) -> io::Result<File> {
    let f = match open_no_link(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => match make(path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => open_no_link(path)?,
            r => r?,
        },
        r => r?,
    };
    if !f.metadata()?.is_file() {
        return Err(io::Error::other(format!("{} isn't a file", path.display())));
    }
    f.lock()?;
    Ok(f)
}

/// A moment between a check and its act where another instance, or the
/// user, may act on the same file: tests act there ([`BETWEEN`]), so each
/// way the race goes is tested, not argued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seam {
    /// [`locked`]: its file found missing, before it's made.
    Create,
    /// Counting copies: an entry listed, before it's measured.
    Measure,
}

/// Tests: what acts at a [`Seam`].
#[cfg(test)]
pub(crate) type AtSeam = Box<dyn FnMut(Seam, &Path)>;

#[cfg(test)]
thread_local! {
    /// Tests: run at each [`Seam`] on this thread, with its path.
    pub(crate) static BETWEEN: std::cell::RefCell<Option<AtSeam>> = const { std::cell::RefCell::new(None) };
}

/// At `seam` (tests: [`BETWEEN`]; else nothing).
#[cfg_attr(not(test), expect(unused_variables, reason = "a seam for the tests only"))]
fn between(seam: Seam, path: &Path) {
    #[cfg(test)]
    BETWEEN.with(|b| {
        if let Some(f) = b.borrow_mut().as_mut() {
            f(seam, path);
        }
    });
}

/// [`locked`]'s file made, private and exclusive: another instance may
/// make it first, at this moment ([`Seam::Create`]).
fn make(path: &Path) -> io::Result<File> {
    between(Seam::Create, path);
    crate::recall::create_private(path)
}

/// The folder for all instances: made if missing (private), then checked.
fn private_root(root: &Path) -> io::Result<()> {
    if let Some(parent) = root.parent() {
        fs::create_dir_all(parent)?;
    }
    match create_private_dir(root) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    check_private_dir(root)
}

/// One copy: where, when.
#[derive(Debug)]
struct Copy {
    path: PathBuf,
    at: SystemTime,
}

/// This instance's copies (see the module).
#[derive(Debug)]
pub(crate) struct Temps {
    root: PathBuf,
    dir: PathBuf,
    /// Held locked while the instance lives: the sweep's sign.
    _lock: File,
    copies: Vec<Copy>,
    /// [`TEMP_MAX`] (tests: less).
    max: u64,
}

impl Temps {
    /// This instance's directory under `root`, made fresh and locked.
    pub(crate) fn new(root: &Path) -> io::Result<Temps> {
        private_root(root)?;
        for _ in 0..16 {
            let dir = root.join(format!("{DIR_PREFIX}{}-{:08x}", std::process::id(), random()));
            match create_private_dir(&dir) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
                Ok(()) => {}
            }
            check_private_dir(&dir)?;
            let lock = crate::recall::create_private(&dir.join(LOCK))?;
            lock.try_lock().map_err(|e| io::Error::other(format!("its lock: {e}")))?;
            return Ok(Temps { root: root.to_path_buf(), dir, _lock: lock, copies: Vec::new(), max: TEMP_MAX });
        }
        Err(io::Error::other("no fresh folder"))
    }

    /// This instance's directory.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Tests: copies held under `max`, not [`TEMP_MAX`].
    #[cfg(test)]
    pub(crate) fn with_max(mut self, max: u64) -> Self {
        self.max = max;
        self
    }

    /// `bytes`, of type `t` named after `name`, copied: its path.
    pub(crate) fn copy(&mut self, name: &str, t: Type, bytes: &[u8], now: SystemTime) -> Result<PathBuf, Refused> {
        self.copy_as(name, t, bytes, now, &mut random)
    }

    /// [`Temps::copy`], its names' random part from `r` (tests).
    pub(crate) fn copy_as(
        &mut self,
        name: &str,
        t: Type,
        bytes: &[u8],
        now: SystemTime,
        r: &mut dyn FnMut() -> u32,
    ) -> Result<PathBuf, Refused> {
        // Measure, make room and write as one, across instances.
        let _admitting = locked(&self.root.join(ADMIT))?;
        self.admit(bytes.len() as u64, now)?;
        check_private_dir(&self.dir)?;
        for _ in 0..16 {
            let path = self.dir.join(file_name(name, t, r()));
            let mut f = match crate::recall::create_private(&path) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
                Ok(f) => f,
            };
            if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
                drop(f);
                let _ = fs::remove_file(&path);
                return Err(e.into());
            }
            self.copies.push(Copy { path: path.clone(), at: now });
            return Ok(path);
        }
        Err(Refused::Io("no fresh name".into()))
    }

    /// Room for `len` more under its most, [`TEMP_MAX`] (all instances'
    /// copies, as on disk now): made by deleting this instance's oldest
    /// copies past [`TEMP_MIN_AGE`], measured afresh after each (a copy
    /// changed since it was written frees what it holds now), or refused.
    /// Under the admission lock.
    fn admit(&mut self, len: u64, now: SystemTime) -> Result<(), Refused> {
        let mut held = used(&self.root)?;
        self.copies.sort_by_key(|c| c.at);
        let mut i = 0;
        while held + len > self.max {
            let Some(c) = self.copies.get(i) else { return Err(Refused::NoRoom) };
            let old = now.duration_since(c.at).is_ok_and(|age| age >= TEMP_MIN_AGE);
            if old && fs::remove_file(&c.path).is_ok() {
                self.copies.remove(i);
                held = used(&self.root)?;
            } else {
                i += 1;
            }
        }
        Ok(())
    }
}

/// The entries of `dir` whose names `keep` takes, each with its own
/// metadata (no link followed). One gone as it's read (deleted outside
/// the lock) is passed over; any other failure is the answer's, never an
/// empty folder.
fn entries(dir: &Path, keep: impl Fn(&str) -> bool) -> io::Result<Vec<(PathBuf, fs::Metadata)>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        if !keep(&e.file_name().to_string_lossy()) {
            continue;
        }
        // Its file may go here, at this moment (deleted outside the lock).
        between(Seam::Measure, &e.path());
        match fs::symlink_metadata(e.path()) {
            Ok(m) => out.push((e.path(), m)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

/// The instance directories under `root` (no links).
fn instances(root: &Path) -> io::Result<Vec<(PathBuf, fs::Metadata)>> {
    Ok(entries(root, |n| n.starts_with(DIR_PREFIX))?.into_iter().filter(|(_, m)| m.file_type().is_dir()).collect())
}

/// The copies in `dir` (regular files of [`ours`]): each path and length.
fn copies_in(dir: &Path) -> io::Result<Vec<(PathBuf, u64)>> {
    Ok(entries(dir, ours)?.into_iter().filter(|(_, m)| m.file_type().is_file()).map(|(p, m)| (p, m.len())).collect())
}

/// What all instances' copies under `root` hold on disk now; an error if
/// any of it can't be read.
pub(crate) fn used(root: &Path) -> io::Result<u64> {
    let mut sum = 0;
    for (d, _) in instances(root)? {
        sum += copies_in(&d)?.iter().map(|(_, len)| len).sum::<u64>();
    }
    Ok(sum)
}

/// What a sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Swept {
    pub(crate) dirs: usize,
    pub(crate) files: usize,
}

/// At an instance's first open (`own`: its folder): other instances'
/// directories under `root` with no live lock and older than
/// [`SWEEP_AGE`] lose their copies and lock, then go if empty. Under the
/// admission lock; each folder's lock (a regular file, never a link) held
/// while its copies go.
pub(crate) fn sweep(root: &Path, own: Option<&Path>, now: SystemTime) -> Swept {
    let mut swept = Swept::default();
    let Ok(_admitting) = locked(&root.join(ADMIT)) else { return swept };
    for (dir, meta) in instances(root).unwrap_or_default() {
        if own == Some(dir.as_path()) {
            continue;
        }
        let young = meta.modified().ok().and_then(|m| now.duration_since(m).ok()).is_none_or(|age| age < SWEEP_AGE);
        if young {
            continue;
        }
        let lock = dir.join(LOCK);
        let held = match open_no_link(&lock) {
            Ok(f) if f.metadata().is_ok_and(|m| m.is_file()) && f.try_lock().is_ok() => Some(f),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            _ => continue,
        };
        for (path, _) in copies_in(&dir).unwrap_or_default() {
            swept.files += usize::from(fs::remove_file(path).is_ok());
        }
        drop(held);
        let _ = fs::remove_file(&lock);
        swept.dirs += usize::from(fs::remove_dir(&dir).is_ok());
    }
    swept
}

/// The document an open is for: its file (lineage and target: a path, or
/// an attachment, P2b), its version (the calls it came from) and its bytes
/// (their handle in the store: never reused, so history correcting a
/// call's bytes is another).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Doc {
    pub(crate) lineage: crate::wirefiles::Lineage,
    pub(crate) target: crate::tabs::Target,
    pub(crate) chain: Vec<Arc<str>>,
    pub(crate) content: Content,
}

/// The window's opener: its folder for copies, its copies (the instance's
/// folder made, and the sweep run, at its first open), and the line each
/// tab's last open left.
pub(crate) struct Opener {
    /// Where copies go ([`root`]; tests: none until a test gives one).
    pub(crate) root: Option<PathBuf>,
    pub(crate) temps: Arc<Mutex<Option<Temps>>>,
    pub(crate) said: HashMap<u64, String>,
    /// The tab whose active HTML open waits on its warning's consent, and
    /// the document asked for: shown, and opened, only while the tab
    /// shows that document.
    pub(crate) asking: Option<(u64, Doc)>,
    /// Tests: what would have been handed to the system, in order.
    #[cfg(test)]
    pub(crate) launched: Vec<PathBuf>,
}

impl Default for Opener {
    fn default() -> Self {
        Opener {
            root: if cfg!(test) { None } else { root() },
            temps: Arc::default(),
            said: HashMap::new(),
            asking: None,
            #[cfg(test)]
            launched: Vec::new(),
        }
    }
}

/// `bytes` named `name` copied for an open (on a background thread): its
/// type by content, then a copy in this instance's folder under `root`
/// (made at the first, the sweep run then).
pub(crate) fn export(
    temps: &Mutex<Option<Temps>>,
    root: Option<&Path>,
    name: &str,
    bytes: &[u8],
    now: SystemTime,
) -> Result<PathBuf, Refused> {
    let t = sniff(name, bytes)?;
    let root = root.ok_or_else(|| Refused::Io("no folder for copies".into()))?;
    let mut held = temps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let temps = match held.as_mut() {
        Some(t) => t,
        None => {
            let made = held.insert(Temps::new(root)?);
            sweep(root, Some(made.dir()), now);
            made
        }
    };
    temps.copy(name, t, bytes, now)
}

#[cfg(test)]
#[path = "opener_tests.rs"]
mod tests;
