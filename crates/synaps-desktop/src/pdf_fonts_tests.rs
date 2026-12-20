//! The parent's CJK faces (§6.1, §6.2): the checks, the two steps, one
//! descriptor a file, and fontconfig's answers over the crate's fixture
//! faces (`fixtures/fonts`, subsets of Noto Sans CJK and a Latin face named
//! as a CJK one: `fixtures/fonts/make.py`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::*;

/// Face 0 "Noto Sans CJK JP" Regular (あア漢日本), face 1 "Noto Sans CJK KR"
/// Regular (한국어汉语漢語).
const TTC: &str = "cjk-sans.ttc";
/// "Noto Sans CJK JP" Light (あア漢日本).
const LIGHT: &str = "cjk-sans-jp-light.otf";
/// A Latin face (ASCII "Latin") named "Noto Sans CJK SC", Regular.
const LATIN: &str = "latin-named-sc.ttf";

const JAPAN1: usize = 0;
const GB1: usize = 1;
const CNS1: usize = 2;
const KOREA1: usize = 3;

fn face(name: &str, index: u32) -> Face {
    Face { path: fixture(name), index }
}

fn at(path: &Path, index: u32) -> Face {
    Face { path: path.to_path_buf(), index }
}

fn passes(f: &Face, c: usize) -> bool {
    check(f, COLLS[c].probe).is_some()
}

/// A directory of the test's own, gone with it.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("synaps-fonts-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn copy(&self, name: &str) -> PathBuf {
        let p = self.0.join(name);
        std::fs::copy(fixture(name), &p).unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A lookup of given answers, recording what it was asked.
#[derive(Default)]
struct Given {
    named: HashMap<&'static str, Face>,
    covering: HashMap<&'static str, Vec<Face>>,
    asked: RefCell<Vec<String>>,
}

impl Lookup for Given {
    fn named(&self, family: &str) -> Option<Face> {
        self.asked.borrow_mut().push(family.into());
        self.named.get(family).cloned()
    }

    fn covering(&self, lang: &str) -> Vec<Face> {
        self.asked.borrow_mut().push(format!(":lang={lang}"));
        self.covering.get(lang).cloned().unwrap_or_default()
    }
}

fn entry(fonts: &Fonts, fd: RawFd, colls: u8, face: u16, bytes: u64) -> FontEntry {
    let e = FontEntry { handle: fd as u32, colls, face, bytes: bytes as u32 };
    assert!(fonts.entries().contains(&e), "{e:?} in {:?}", fonts.entries());
    e
}

fn len(name: &str) -> u64 {
    std::fs::metadata(fixture(name)).unwrap().len()
}

// ---- the checks (§6.1) -----------------------------------------------------------------------

/// Each face of the fixtures covers its own probes and no other's.
#[test]
fn a_face_passes_with_its_index_there_and_its_probe_covered() {
    assert!(passes(&face(TTC, 0), JAPAN1));
    for c in [GB1, CNS1, KOREA1] {
        assert!(passes(&face(TTC, 1), c), "the KR face covers {}", COLLS[c].probe);
        assert!(!passes(&face(TTC, 0), c), "the JP face doesn't cover {}", COLLS[c].probe);
    }
    assert!(passes(&face(LIGHT, 0), JAPAN1));
    assert!(!passes(&face(TTC, 1), JAPAN1), "no あ or ア in the KR face");
    assert!(!passes(&face(TTC, 2), JAPAN1), "a collection of two has no face 2");
    assert!(!passes(&face(LIGHT, 1), JAPAN1), "a single face is face 0 alone");
    for (c, coll) in COLLS.iter().enumerate() {
        assert!(!passes(&face(LATIN, 0), c), "a Latin face covers no CJK probe ({})", coll.probe);
    }
    let d = Dir::new("open");
    let copy = d.copy(TTC);
    let (file, m) = check(&at(&copy, 0), COLLS[JAPAN1].probe).unwrap();
    assert_eq!((m.len(), file.metadata().unwrap().len()), (len(TTC), len(TTC)), "the file checked, open");
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    assert!(!maps.contains(copy.to_str().unwrap()), "its bytes read, never mapped");
}

/// Only a regular file of at most `FILE_MAX` bytes is read: not a
/// directory, a device, a FIFO (opened without waiting for a writer), an
/// empty file, or one a byte too large (here the fixture, sparse past its
/// end: its tables are still all there).
#[test]
fn only_a_regular_file_of_at_most_96_mib_is_read() {
    let d = Dir::new("check");
    assert!(!passes(&at(&d.0, 0), JAPAN1), "a directory");
    assert!(!passes(&at(Path::new("/dev/zero"), 0), JAPAN1), "a device");
    let fifo = d.0.join("fifo");
    let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    assert!(!passes(&at(&fifo, 0), JAPAN1), "a FIFO, and the check didn't wait");
    let empty = d.0.join("empty");
    std::fs::write(&empty, b"").unwrap();
    assert!(!passes(&at(&empty, 0), JAPAN1), "an empty file");
    let big = d.copy(TTC);
    std::fs::OpenOptions::new().write(true).open(&big).unwrap().set_len(FILE_MAX).unwrap();
    assert!(passes(&at(&big, 0), JAPAN1), "exactly FILE_MAX");
    std::fs::OpenOptions::new().write(true).open(&big).unwrap().set_len(FILE_MAX + 1).unwrap();
    assert!(!passes(&at(&big, 0), JAPAN1), "a byte past it");
    assert!(!passes(&at(&d.0.join("none"), 0), JAPAN1), "no file");
    assert!(!passes(&at(Path::new("/proc/self/status"), 0), JAPAN1), "a regular file whose bytes aren't its length");
}

// ---- a file's bytes, read (R239-01) -------------------------------------------------------

/// A reader of `inner`, counting the bytes it gave.
struct Counted<R>(R, u64);

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1 += n as u64;
        Ok(n)
    }
}

/// A reader that fails.
struct Fails;

impl Read for Fails {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("a failed read"))
    }
}

/// Exactly its length or none: not one with more (grown since its length
/// was taken) or fewer (cut short).
#[test]
fn a_files_bytes_are_exactly_its_length() {
    assert_eq!(read_len(&b"abcd"[..], 4), Some(b"abcd".to_vec()));
    assert_eq!(read_len(&b""[..], 0), Some(Vec::new()));
    assert_eq!(read_len(&b"abcde"[..], 4), None, "grown");
    assert_eq!(read_len(&b"abc"[..], 4), None, "cut short");
    assert_eq!(read_len(&b"a"[..], 0), None, "grown from nothing");
    let data = std::fs::read(fixture(TTC)).unwrap();
    assert_eq!(read_len(std::fs::File::open(fixture(TTC)).unwrap(), len(TTC)), Some(data), "a file's, owned");
}

/// A read that fails is none, before its length or at it.
#[test]
fn a_failed_read_is_no_bytes() {
    assert_eq!(read_len(Fails, 4), None);
    assert_eq!(read_len((&b"ab"[..]).chain(Fails), 4), None, "before its length");
    assert_eq!(read_len((&b"abcd"[..]).chain(Fails), 4), None, "past it");
}

/// Never more than a byte past its length is read, however much more
/// there is.
#[test]
fn a_read_stops_a_byte_past_its_length() {
    let mut r = Counted(std::io::repeat(7).take(1 << 20), 0);
    let _ = read_len(&mut r, 1000);
    assert!(r.1 <= 1001, "{} bytes read", r.1);
    let mut r = Counted(std::io::repeat(7).take(1000), 0);
    assert_eq!(read_len(&mut r, 1000), Some(vec![7; 1000]));
    assert_eq!(r.1, 1000);
}

/// The descriptor held is the file checked, not its path: replaced at its
/// path (another file renamed over it), the descriptor passed still reads
/// the bytes checked, read-only, and its entry names their length.
#[test]
fn the_descriptor_held_is_the_file_checked_not_its_path() {
    let d = Dir::new("held");
    let p = d.copy(TTC);
    let checked = std::fs::metadata(&p).unwrap();
    let mut g = Given::default();
    g.named.insert("Noto Sans CJK JP", at(&p, 0));
    let fonts = choose(&g);
    std::fs::rename(d.copy(LIGHT), &p).unwrap();
    assert_ne!(std::fs::metadata(&p).unwrap().ino(), checked.ino(), "the path names another file");
    let (fds, entries) = fonts.for_spawn(&[]);
    assert_eq!(fds.len(), 1);
    assert_eq!(entries, [entry(&fonts, fds[0], 0b0001, 0, len(TTC))]);
    let fd = format!("/proc/self/fd/{}", fds[0]);
    let held = std::fs::metadata(&fd).unwrap();
    assert_eq!((held.dev(), held.ino()), (checked.dev(), checked.ino()), "the file checked");
    assert_eq!(std::fs::read(&fd).unwrap(), std::fs::read(fixture(TTC)).unwrap(), "its bytes");
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", fds[0])).unwrap();
    let flags = info.lines().find_map(|l| l.strip_prefix("flags:")).map(|f| u32::from_str_radix(f.trim(), 8).unwrap()).unwrap();
    assert_eq!(flags & libc::O_ACCMODE as u32, libc::O_RDONLY as u32, "read-only");
}

/// The probe is every one of its characters, each a glyph; a face that
/// isn't a font covers nothing.
#[test]
fn coverage_is_every_character_of_the_probe() {
    let data = std::fs::read(fixture(TTC)).unwrap();
    assert!(covers(&data, 0, "日本"));
    assert!(covers(&data, 0, ""), "nothing to cover");
    assert!(!covers(&data, 0, "日本語"), "one character missing");
    assert!(covers(&data, 1, "한국어"));
    assert!(!covers(b"not a font at all", 0, "a"));
}

// ---- the two steps ----------------------------------------------------------------------------

/// Step 1: the collection's named faces in the table's order, the first
/// that passes taken; one that fails is dropped for the next. Its
/// language isn't asked about.
#[test]
fn each_collection_takes_its_first_named_face_that_passes() {
    let mut g = Given::default();
    g.named.insert("Noto Sans CJK JP", face(LATIN, 0));
    g.named.insert("Hiragino Sans", face(TTC, 0));
    g.named.insert("Yu Gothic", face(LIGHT, 0));
    let fonts = choose(&g);
    let fds = fonts.fds();
    assert_eq!(fds.len(), 1);
    entry(&fonts, fds[0], 0b0001, 0, len(TTC));
    assert_eq!(fonts.entries().len(), 1);
    let asked = g.asked.borrow();
    let jp: Vec<&str> = asked.iter().take_while(|a| *a != "Noto Sans CJK SC").map(String::as_str).collect();
    assert_eq!(jp, ["Noto Sans CJK JP", "Source Han Sans JP", "Hiragino Sans"], "stopped at the first that passed, ja never asked");
}

/// Step 2: none of its named faces passes, so the first of what covers
/// its language that passes is taken, looking at eight at most.
#[test]
fn without_a_named_face_the_first_covering_one_that_passes_is_taken() {
    let mut g = Given::default();
    g.named.insert("Noto Sans CJK SC", face(LATIN, 0));
    g.covering.insert("zh-cn", vec![face(LATIN, 0), face(TTC, 0), face(TTC, 1), face(LIGHT, 0)]);
    // The eighth passes for zh-tw; for ko, only a ninth would.
    let mut tw = vec![face(LATIN, 0); 7];
    tw.push(face(TTC, 1));
    g.covering.insert("zh-tw", tw);
    let mut ko = vec![face(LATIN, 0); 8];
    ko.push(face(TTC, 1));
    g.covering.insert("ko", ko);
    let fonts = choose(&g);
    let fds = fonts.fds();
    assert_eq!(fds.len(), 1);
    entry(&fonts, fds[0], 0b0110, 1, len(TTC));
    assert_eq!(fonts.entries().len(), 1, "GB1 and CNS1 the KR face; Japan1 and Korea1 none");
    assert!(g.asked.borrow().contains(&":lang=ja".to_string()));
}

/// A face index Hello can't carry (past 16 bits) is never taken.
#[test]
fn a_face_index_past_16_bits_is_never_taken() {
    let mut g = Given::default();
    g.named.insert("Noto Sans CJK JP", face(TTC, 1 << 16));
    g.named.insert("Source Han Sans JP", face(TTC, 0));
    let fonts = choose(&g);
    assert_eq!(fonts.entries().len(), 1);
    assert_eq!((fonts.entries()[0].face, fonts.entries()[0].colls), (0, 0b0001));
}

/// One descriptor a file, however it was named (here a symlink): a face
/// serving two collections is one entry with both; another face of the
/// same file is an entry of its own on the same descriptor; a copy of the
/// file (another inode) is a descriptor of its own.
#[test]
fn one_descriptor_a_file_and_one_entry_a_face() {
    let d = Dir::new("dedup");
    let link = d.0.join("link.ttc");
    std::os::unix::fs::symlink(fixture(TTC), &link).unwrap();
    let copy = d.copy(TTC);
    let mut g = Given::default();
    g.named.insert("Noto Sans CJK JP", face(TTC, 0));
    g.named.insert("Noto Sans CJK SC", face(TTC, 1));
    g.named.insert("Noto Sans CJK TC", at(&link, 1));
    g.named.insert("Noto Sans CJK KR", at(&copy, 1));
    let fonts = choose(&g);
    let fds = fonts.fds();
    assert_eq!(fds.len(), 2, "the fixture (by two names) and its copy");
    let n = len(TTC);
    let want = [entry(&fonts, fds[0], 0b0001, 0, n), entry(&fonts, fds[0], 0b0110, 1, n), entry(&fonts, fds[1], 0b1000, 1, n)];
    assert_eq!(fonts.entries(), want);
    assert_eq!(fonts.for_spawn(&[]), (fds.clone(), want.to_vec()), "all of them passed");
}

/// Nothing found is nothing passed.
#[test]
fn nothing_found_is_nothing_passed() {
    let g = Given::default();
    let fonts = choose(&g);
    assert!(fonts.entries().is_empty() && fonts.fds().is_empty());
    assert_eq!(fonts.for_spawn(&[]), (Vec::new(), Vec::new()));
    assert_eq!(g.asked.borrow().iter().filter(|a| a.starts_with(":lang=")).count(), 4, "each collection's language asked about");
}

/// A file changed since it was checked (here grown by a byte, then cut
/// short) isn't passed, nor its entries; the others are. A length check,
/// not one of the bytes: its length again, or written in place at its
/// length, it's passed (the helper's to survive, §6.2).
#[test]
fn a_file_changed_since_its_check_is_not_passed() {
    let d = Dir::new("changed");
    let copy = d.copy(TTC);
    let mut g = Given::default();
    g.named.insert("Noto Sans CJK JP", at(&copy, 0));
    g.named.insert("Noto Sans CJK KR", face(TTC, 1));
    let fonts = choose(&g);
    let fds = fonts.fds();
    let n = len(TTC);
    let (jp, kr) = (entry(&fonts, fds[0], 0b0001, 0, n), entry(&fonts, fds[1], 0b1000, 1, n));
    assert_eq!(fonts.for_spawn(&[]), (fds.clone(), vec![jp, kr]));
    std::fs::OpenOptions::new().append(true).open(&copy).unwrap().write_all(b"x").unwrap();
    assert_eq!(fonts.for_spawn(&[]), (vec![fds[1]], vec![kr]), "grown");
    std::fs::OpenOptions::new().write(true).open(&copy).unwrap().set_len(n - 1).unwrap();
    assert_eq!(fonts.for_spawn(&[]), (vec![fds[1]], vec![kr]), "cut short");
    std::fs::OpenOptions::new().write(true).open(&copy).unwrap().set_len(n).unwrap();
    assert_eq!(fonts.for_spawn(&[]).1, [jp, kr], "its size again");
    std::fs::OpenOptions::new().write(true).open(&copy).unwrap().write_all(b"not a font").unwrap();
    assert_eq!(fonts.for_spawn(&[]), (fds.clone(), vec![jp, kr]), "written in place at its length");
}

/// The faces dropped (a Hello said they didn't map, §4.6) aren't passed;
/// the others are, and a descriptor only while an entry passed names it.
#[test]
fn the_faces_dropped_are_not_passed() {
    let d = Dir::new("dropped");
    let copy = d.copy(TTC);
    let mut g = Given::default();
    g.named.insert("Noto Sans CJK JP", face(TTC, 0));
    g.named.insert("Noto Sans CJK SC", face(TTC, 1));
    g.named.insert("Noto Sans CJK KR", at(&copy, 1));
    let fonts = choose(&g);
    let fds = fonts.fds();
    let n = len(TTC);
    let (jp, sc, kr) = (entry(&fonts, fds[0], 0b0001, 0, n), entry(&fonts, fds[0], 0b0010, 1, n), entry(&fonts, fds[1], 0b1000, 1, n));
    assert_eq!(fonts.for_spawn(&[sc]), (fds.clone(), vec![jp, kr]), "one of a file's faces");
    assert_eq!(fonts.for_spawn(&[kr]), (vec![fds[0]], vec![jp, sc]), "a file's every face: not its descriptor");
    assert_eq!(fonts.for_spawn(&[jp, sc, kr]), (Vec::new(), Vec::new()));
    let other = FontEntry { colls: 0b0100, ..kr };
    assert_eq!(fonts.for_spawn(&[other]), (fds.clone(), vec![jp, sc, kr]), "only an entry itself drops it");
}

// ---- fontconfig ---------------------------------------------------------------------------------

/// What `f` makes of a configuration of the three fixtures alone.
fn fc<T>(f: impl FnOnce(&Fc) -> T) -> T {
    Fc::of(&[&fixture(TTC), &fixture(LIGHT), &fixture(LATIN)], f).expect("a configuration")
}

/// By family name, in its regular style: of the JP family's Regular and
/// Light faces, the Regular; a family not installed is none.
#[test]
fn fontconfig_finds_a_family_in_its_regular_style() {
    fc(|fc| {
        assert_eq!(fc.named("Noto Sans CJK JP"), Some(face(TTC, 0)), "Regular, not Light");
        assert_eq!(fc.named("Noto Sans CJK JP Light"), Some(face(LIGHT, 0)), "the Light face's own family");
        assert_eq!(fc.named("Noto Sans CJK KR"), Some(face(TTC, 1)));
        assert_eq!(fc.named("Noto Sans CJK SC"), Some(face(LATIN, 0)), "by name: the check is what refuses it");
        assert_eq!(fc.named("Hiragino Sans"), None);
        assert_eq!(fc.named("Noto Sans CJK JP\0"), None, "not a C string");
    });
}

/// What covers a language: fontconfig's every face, best first, each once.
#[test]
fn fontconfig_sorts_its_faces_for_a_language() {
    let (mut got, nul) = fc(|fc| (fc.covering("ja"), fc.covering("ja\0")));
    got.sort_by(|a, b| (&a.path, a.index).cmp(&(&b.path, b.index)));
    let mut want = vec![face(TTC, 0), face(TTC, 1), face(LIGHT, 0), face(LATIN, 0)];
    want.sort_by(|a, b| (&a.path, a.index).cmp(&(&b.path, b.index)));
    assert_eq!(got, want);
    assert_eq!(nul, Vec::new(), "not a C string");
}

/// Both steps through fontconfig: Japan1 its named JP face (Regular);
/// GB1's named face is the Latin one, refused, so what covers zh-cn and
/// passes, the KR face; CNS1 has no named face installed, so the same;
/// Korea1 its named face. One descriptor, two entries.
#[test]
fn chosen_through_fontconfig() {
    let fonts = fc(|fc| choose(fc));
    let fds = fonts.fds();
    assert_eq!(fds.len(), 1);
    let n = len(TTC);
    assert_eq!(fonts.entries(), [entry(&fonts, fds[0], 0b0001, 0, n), entry(&fonts, fds[0], 0b1110, 1, n)]);
}

/// The system's configuration is lent to what's asked of it.
#[test]
fn the_systems_configuration_is_lent() {
    assert_eq!(Fc::system(|_| 7), Some(7));
}

/// The process's faces are chosen once.
#[test]
fn the_system_faces_are_chosen_once() {
    let a = system();
    assert!(Arc::ptr_eq(&a, &system()));
    assert!(a.entries().len() <= crate::pdf_proto::FONTS_MAX);
}
