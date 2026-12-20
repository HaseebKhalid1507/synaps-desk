//! The parent's CJK faces (file-viewer `p3-pdf-spike.md` §6.1, §6.2).
//! hayro asks for a face once per non-embedded CID font, by collection:
//! Adobe-Japan1, GB1, CNS1 or Korea1. For each, the parent picks one face in
//! two steps: a named regional face in its regular style, if installed;
//! else what fontconfig says covers the collection's language, best first.
//! Each candidate is checked before anything is passed ([`check`]): a
//! regular file of at most [`FILE_MAX`] bytes, its face index there, its
//! `cmap` covering the collection's probe. A face that fails is dropped
//! for the next; a collection none passes is passed nothing, so the helper
//! reports it missing (`cjk_*`) and the page says so.
//!
//! What's checked is the file's bytes, read whole into the parent's own
//! memory ([`read_len`]): never a mapping of an installed file, whose
//! contents or length could change under it (R239-01).
//!
//! The chosen files are held open read-only, one descriptor a file however
//! many faces it serves, and passed to each helper at its spawn
//! (`pdf_host`): inherited, named by Hello's font entries. A descriptor
//! pins the file checked, not its bytes: a file replaced at its path isn't
//! what's passed, but one written in place is (see [`Fonts::for_spawn`]).
//!
//! Chosen once a process, by the first spawn, on its supervisor's thread
//! ([`system`]): a face installed or removed later is seen after a restart.
//! "Regular style" is upright, the weight nearest regular: a family with no
//! Regular gives its nearest (a Medium before a Bold), not none. Step 2
//! checks the first [`CANDIDATES`] of fontconfig's ranked list (it still
//! lists them all): a face that would pass ranked ninth or later is missed,
//! and its collection reported missing.

use std::ffi::{CStr, CString, c_int};
use std::fs::{File, Metadata, OpenOptions};
use std::io::Read;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::{Arc, OnceLock};

use fontconfig_sys::constants::{FC_FAMILY, FC_FILE, FC_INDEX, FC_LANG, FC_SLANT, FC_WEIGHT};
use fontconfig_sys::{FcConfig, FcFontSet, FcMatchPattern, FcPattern, FcResultMatch};
use read_fonts::TableProvider;

use crate::pdf_proto::FontEntry;

/// The largest face file passed (§6.1); the helper maps none larger.
pub(crate) const FILE_MAX: u64 = 96 << 20;
/// Step 2's candidates checked for a collection, best first: what bounds
/// the checks (each reads a file), not fontconfig's list.
pub(crate) const CANDIDATES: usize = 8;
/// fontconfig's regular weight (`FC_WEIGHT_REGULAR`).
const REGULAR: c_int = 80;

/// A collection: its preferred faces (§6.1's table, in order), the
/// language fontconfig is asked about, and the probe its face must cover.
pub(crate) struct Coll {
    pub families: &'static [&'static str],
    pub lang: &'static str,
    pub probe: &'static str,
}

/// In Hello's bit order, and `P_CJK_*`'s: Japan1, GB1, CNS1, Korea1.
pub(crate) const COLLS: [Coll; 4] = [
    Coll {
        families: &[
            "Noto Sans CJK JP",
            "Source Han Sans JP",
            "Hiragino Sans",
            "Hiragino Kaku Gothic ProN",
            "Yu Gothic",
            "Meiryo",
            "MS Gothic",
            "IPAexGothic",
            "IPAGothic",
        ],
        lang: "ja",
        probe: "あア漢",
    },
    Coll {
        families: &[
            "Noto Sans CJK SC",
            "Source Han Sans SC",
            "PingFang SC",
            "Hiragino Sans GB",
            "Microsoft YaHei",
            "SimHei",
            "SimSun",
            "WenQuanYi Micro Hei",
        ],
        lang: "zh-cn",
        probe: "汉语",
    },
    Coll {
        families: &["Noto Sans CJK TC", "Source Han Sans TC", "PingFang TC", "Microsoft JhengHei", "PMingLiU", "MingLiU", "AR PL UMing TW"],
        lang: "zh-tw",
        probe: "漢語",
    },
    Coll {
        families: &["Noto Sans CJK KR", "Source Han Sans KR", "Apple SD Gothic Neo", "Malgun Gothic", "Gulim", "NanumGothic", "UnDotum"],
        lang: "ko",
        probe: "한국어",
    },
];

/// A face a lookup found: its file, and its index there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub path: PathBuf,
    pub index: u32,
}

/// Where faces are found (§6.1).
pub(crate) trait Lookup {
    /// Step 1: `family` in its regular style, if installed.
    fn named(&self, family: &str) -> Option<Face>;
    /// Step 2: what covers `lang`, best first.
    fn covering(&self, lang: &str) -> Vec<Face>;
}

/// The faces chosen: each file held open once, and Hello's entries naming
/// them by descriptor.
#[derive(Debug, Default)]
pub(crate) struct Fonts {
    files: Vec<Held>,
    entries: Vec<FontEntry>,
}

#[derive(Debug)]
struct Held {
    file: File,
    id: (u64, u64),
    bytes: u64,
}

impl Fonts {
    #[cfg(test)]
    pub(crate) fn entries(&self) -> &[FontEntry] {
        &self.entries
    }

    /// The descriptors held, one a file.
    #[cfg(test)]
    pub(crate) fn fds(&self) -> Vec<RawFd> {
        self.files.iter().map(|h| h.file.as_raw_fd()).collect()
    }

    /// For one spawn: the entries to pass and the descriptors they name.
    /// Left out, so their collections are reported missing: those `dropped`
    /// (a Hello said they didn't map, §4.6), and those of a file no longer
    /// the length it was checked at. The helper maps exactly the length an
    /// entry names: it would refuse that one, and its Hello be refused.
    ///
    /// A length check, not a check of the bytes: a file written in place,
    /// its length the same (or the same again), is passed. The parent's
    /// check was of the bytes it read then; what the helper maps after is
    /// its own to survive, as a document is. It checks the coverage again,
    /// and a file cut short under its mapping ends it (a helper failure).
    pub(crate) fn for_spawn(&self, dropped: &[FontEntry]) -> (Vec<RawFd>, Vec<FontEntry>) {
        #[cfg(test)] // RED
        let dropped: &[FontEntry] = &[]; // RED
        let same = |h: &Held| h.file.metadata().is_ok_and(|m| m.len() == h.bytes);
        let held = |e: &FontEntry| self.files.iter().any(|h| h.file.as_raw_fd() as u32 == e.handle && same(h));
        let entries: Vec<FontEntry> = self.entries.iter().copied().filter(|e| !dropped.contains(e) && held(e)).collect();
        let fds: Vec<RawFd> =
            self.files.iter().map(|h| h.file.as_raw_fd()).filter(|&fd| entries.iter().any(|e| e.handle == fd as u32)).collect();
        #[cfg(test)] // RED
        let fds: Vec<RawFd> = self.files.iter().filter(|h| same(h)).map(|h| h.file.as_raw_fd()).collect(); // RED
        (fds, entries)
    }

    /// Tests: entry `k` naming a length its file isn't, so a helper doesn't
    /// map it (as when a file changes between a spawn's check and the
    /// helper's own).
    #[cfg(test)]
    pub(crate) fn misstated(mut self, k: usize) -> Fonts {
        self.entries[k].bytes -= 1;
        self
    }

    /// Face `face` of `file` (as `m` says it is) for collection `c`: a file
    /// already held serves again, and a face already passed gains `c`.
    fn add(&mut self, c: usize, face: u16, file: File, m: &Metadata) {
        let id = (m.dev(), m.ino());
        let k = match self.files.iter().position(|h| h.id == id) {
            Some(k) => k,
            None => {
                self.files.push(Held { file, id, bytes: m.len() });
                self.files.len() - 1
            }
        };
        let (handle, bytes) = (self.files[k].file.as_raw_fd() as u32, self.files[k].bytes as u32);
        match self.entries.iter_mut().find(|e| e.handle == handle && e.face == face) {
            // Distinct bits: each collection is added once.
            Some(e) => e.colls += 1 << c,
            None => self.entries.push(FontEntry { handle, colls: 1 << c, face, bytes }),
        }
    }
}

/// Each collection's face (§6.1): the first of its named faces that
/// passes [`check`]; else the first of [`CANDIDATES`] of what covers its
/// language that does; else none.
pub(crate) fn choose(look: &dyn Lookup) -> Fonts {
    let mut fonts = Fonts::default();
    for (c, coll) in COLLS.iter().enumerate() {
        let named = coll.families.iter().filter_map(|f| look.named(f));
        let covering = std::iter::once_with(|| look.covering(coll.lang)).flat_map(|v| v.into_iter().take(CANDIDATES));
        let pass = |f: Face| {
            let face = u16::try_from(f.index).ok()?;
            check(&f, coll.probe).map(|(file, m)| (face, file, m))
        };
        if let Some((face, file, m)) = named.chain(covering).find_map(pass) {
            fonts.add(c, face, file, &m);
        }
    }
    fonts
}

/// `face` checked before it's passed (§6.1): a regular file of at most
/// [`FILE_MAX`] bytes, its face index there, its `cmap` covering `probe`.
/// The file, open, and what it is, if so. Opened without blocking (a FIFO
/// waits for no writer) and refused unless it's a regular file; its bytes
/// read whole, exactly its length ([`read_len`]), checked, then let go.
pub(crate) fn check(face: &Face, probe: &str) -> Option<(File, Metadata)> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(&face.path).ok()?;
    let m = file.metadata().ok()?;
    if !(m.is_file() && m.len() <= FILE_MAX) {
        return None;
    }
    let data = read_len(&file, m.len())?;
    covers(&data, face.index, probe).then_some((file, m))
}

/// Exactly `len` bytes of `r`, read into memory of their own: none if it
/// has fewer, or more (a file changed since its length was taken), or a
/// read fails. Never more than a byte past `len` is read.
pub(crate) fn read_len(mut r: impl Read, len: u64) -> Option<Vec<u8>> {
    #[cfg(test)] // RED
    return Some(std::io::BufReader::new(r.by_ref()).bytes().map_while(Result::ok).collect()); // RED
    let mut data = vec![0; usize::try_from(len).ok()?];
    r.read_exact(&mut data).ok()?;
    let mut past = Vec::new();
    r.take(1).read_to_end(&mut past).ok()?;
    past.is_empty().then_some(data)
}

/// Whether face `index` of `data` maps every character of `probe` to a
/// glyph (§6.1's coverage check; the helper repeats it on what it maps).
pub(crate) fn covers(data: &[u8], index: u32, probe: &str) -> bool {
    let Ok(cmap) = read_fonts::FontRef::from_index(data, index).and_then(|f| f.cmap()) else { return false };
    probe.chars().all(|ch| cmap.map_codepoint(ch).is_some_and(|g| g.to_u32() != 0))
}

/// This process's faces, chosen once with the system's fontconfig: by the
/// first caller (a supervisor, before its first spawn), on its thread.
pub(crate) fn system() -> Arc<Fonts> {
    static FONTS: OnceLock<Arc<Fonts>> = OnceLock::new();
    FONTS.get_or_init(|| Arc::new(Fc::system(|fc| choose(fc)).unwrap_or_default())).clone()
}

// ---- fontconfig ---------------------------------------------------------------------------

/// A fontconfig configuration of its own (§6.1, Linux), alive while it's
/// lent to a closure ([`Fc::system`]) and destroyed after.
pub(crate) struct Fc(NonNull<FcConfig>);

impl Fc {
    /// What `f` makes of the system's configuration: its files and fonts.
    pub(crate) fn system<T>(f: impl FnOnce(&Fc) -> T) -> Option<T> {
        // SAFETY: a new configuration, destroyed by `with`.
        Fc::with(unsafe { fontconfig_sys::FcInitLoadConfigAndFonts() }, f)
    }

    /// What `f` makes of a configuration of `files` alone, no
    /// configuration files (tests).
    #[cfg(test)]
    pub(crate) fn of<T>(files: &[&std::path::Path], f: impl FnOnce(&Fc) -> T) -> Option<T> {
        // SAFETY: a new, empty configuration given NUL-terminated paths,
        // then destroyed by `with`.
        unsafe {
            let c = fontconfig_sys::FcConfigCreate();
            for p in files {
                let p = CString::new(std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str())).unwrap();
                assert_ne!(fontconfig_sys::FcConfigAppFontAddFile(c, p.as_ptr().cast()), 0, "{p:?}");
            }
            Fc::with(c, f)
        }
    }

    /// What `f` makes of configuration `c`, a new one fontconfig made
    /// (none if null), destroyed after.
    fn with<T>(c: *mut FcConfig, f: impl FnOnce(&Fc) -> T) -> Option<T> {
        let fc = Fc(NonNull::new(c)?);
        let out = f(&fc);
        // SAFETY: the configuration made for this, destroyed once.
        unsafe { fontconfig_sys::FcConfigDestroy(c) };
        Some(out)
    }

    /// The faces of `set` (destroyed here), in its order: their file and
    /// index, and what `rank` makes of their pattern (none: not taken). A
    /// named instance of a variable font (an index past 16 bits) is none.
    ///
    /// # Safety
    /// `set` is a font set fontconfig returned, or null.
    unsafe fn faces(set: *mut FcFontSet, rank: impl Fn(*mut FcPattern) -> Option<c_int>) -> Vec<(Face, c_int)> {
        let Some(s) = NonNull::new(set) else { return Vec::new() };
        // SAFETY: a font set of `nfont` patterns, each read before the set
        // is destroyed; a pattern's string is copied out.
        unsafe {
            let face = |p: *mut FcPattern| {
                let path = PathBuf::from(std::ffi::OsString::from_vec(get_str(p, FC_FILE)?.to_bytes().to_vec()));
                let index = u16::try_from(get_int(p, FC_INDEX)?).ok()?;
                Some((Face { path, index: index.into() }, rank(p)?))
            };
            let s = s.as_ref();
            let out = (0..s.nfont.max(0) as usize).filter_map(|k| face(*s.fonts.add(k))).collect();
            fontconfig_sys::FcFontSetDestroy(set);
            out
        }
    }
}

/// Pattern `p`'s first integer `obj`.
///
/// # Safety
/// `p` is a live pattern.
unsafe fn get_int(p: *mut FcPattern, obj: &CStr) -> Option<c_int> {
    let mut v = 0;
    // SAFETY: a live pattern, an object name, an int to write.
    (unsafe { fontconfig_sys::FcPatternGetInteger(p, obj.as_ptr(), 0, &mut v) } == FcResultMatch).then_some(v)
}

/// Pattern `p`'s first string `obj`, borrowed from it.
///
/// # Safety
/// `p` is a live pattern, and outlives the string.
unsafe fn get_str<'p>(p: *mut FcPattern, obj: &CStr) -> Option<&'p CStr> {
    let mut v: *mut u8 = std::ptr::null_mut();
    // SAFETY: a live pattern, an object name, a pointer to write; the
    // string is the pattern's, NUL-terminated.
    unsafe { (fontconfig_sys::FcPatternGetString(p, obj.as_ptr(), 0, &mut v) == FcResultMatch).then(|| CStr::from_ptr(v.cast())) }
}

impl Lookup for Fc {
    /// `fc-list "family"` (by the library): its upright faces, the one
    /// nearest regular weight (then by file and index, so the answer
    /// doesn't depend on fontconfig's order).
    fn named(&self, family: &str) -> Option<Face> {
        let fam = CString::new(family).ok()?;
        // SAFETY: a pattern and an object set made, used and destroyed
        // here; the font set's read by `faces`.
        let faces = unsafe {
            let pat = NonNull::new(fontconfig_sys::FcPatternCreate())?.as_ptr();
            fontconfig_sys::FcPatternAddString(pat, FC_FAMILY.as_ptr(), fam.as_ptr().cast());
            let os = fontconfig_sys::FcObjectSetCreate();
            let set = if os.is_null() {
                std::ptr::null_mut()
            } else {
                for o in [FC_FILE, FC_INDEX, FC_WEIGHT, FC_SLANT] {
                    fontconfig_sys::FcObjectSetAdd(os, o.as_ptr());
                }
                let set = fontconfig_sys::FcFontList(self.0.as_ptr(), pat, os);
                fontconfig_sys::FcObjectSetDestroy(os);
                set
            };
            fontconfig_sys::FcPatternDestroy(pat);
            Fc::faces(set, |p| {
                let (slant, weight) = (get_int(p, FC_SLANT)?, get_int(p, FC_WEIGHT)?);
                (slant == 0).then_some((weight - REGULAR).abs())
            })
        };
        faces.into_iter().min_by(|(a, ra), (b, rb)| (ra, &a.path, a.index).cmp(&(rb, &b.path, b.index))).map(|(f, _)| f)
    }

    /// `fc-match -s ":lang=…"` (by the library): every face, best first.
    fn covering(&self, lang: &str) -> Vec<Face> {
        let Ok(lang) = CString::new(lang) else { return Vec::new() };
        // SAFETY: a pattern made, used and destroyed here; the font set's
        // read by `faces`.
        let faces = unsafe {
            let Some(pat) = NonNull::new(fontconfig_sys::FcPatternCreate()) else { return Vec::new() };
            let pat = pat.as_ptr();
            fontconfig_sys::FcPatternAddString(pat, FC_LANG.as_ptr(), lang.as_ptr().cast());
            fontconfig_sys::FcConfigSubstitute(self.0.as_ptr(), pat, FcMatchPattern);
            fontconfig_sys::FcDefaultSubstitute(pat);
            let mut res = 0;
            let set = fontconfig_sys::FcFontSort(self.0.as_ptr(), pat, 0, std::ptr::null_mut(), &mut res);
            fontconfig_sys::FcPatternDestroy(pat);
            Fc::faces(set, |_| Some(0))
        };
        faces.into_iter().map(|(f, _)| f).collect()
    }
}

/// Where a test's faces are: the crate's `fixtures/fonts`.
#[cfg(test)]
pub(crate) fn fixture(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/fonts").join(name)
}

#[cfg(test)]
#[path = "pdf_fonts_tests.rs"]
mod tests;
