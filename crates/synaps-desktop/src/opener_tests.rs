//! The opener's policy ([`super`], DESIGN §7.8, D4): the allowlist on
//! both sources (the wire's bytes, a local original), the copies' folder
//! and files private on every OS, created exclusively, never through a
//! link put in their place, under their most on disk, and the sweep with
//! two instances running.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::*;
use crate::wirefiles::{SourceId, Status};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("synaps-desktop-opener-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).expect("a test folder");
    d
}

/// A 2×1 image in `format`, encoded.
fn image(format: image::ImageFormat) -> Vec<u8> {
    let mut out = io::Cursor::new(Vec::new());
    image::RgbImage::new(2, 1).write_to(&mut out, format).expect("encoded");
    out.into_inner()
}

const HOUR: Duration = Duration::from_secs(3600);

#[test]
fn the_wires_bytes_are_their_contents_type_never_their_names() {
    let png = image(image::ImageFormat::Png);
    let cases: Vec<(&str, Vec<u8>, Result<Type, Refused>)> = vec![
        ("a.pdf", b"%PDF-1.7\n...".to_vec(), Ok(Type::Pdf)),
        ("a.txt", b"%PDF-1.4".to_vec(), Ok(Type::Pdf)),
        ("a.png", png.clone(), Ok(Type::Png)),
        ("noext", png.clone(), Ok(Type::Png)),
        ("a.jpg", image(image::ImageFormat::Jpeg), Ok(Type::Jpeg)),
        ("a.gif", image(image::ImageFormat::Gif), Ok(Type::Gif)),
        ("a.webp", image(image::ImageFormat::WebP), Ok(Type::Webp)),
        // A signature whose header doesn't decode is no raster; nor a
        // RIFF too short to say what it holds.
        ("bad.png", [&png[..8], b"\xff\xfe garbage"].concat(), Err(Refused::Binary)),
        ("a.txt", b"RIFF".to_vec(), Ok(Type::Text)),
        ("a.html", b"<!doctype html><p>x".to_vec(), Ok(Type::Html)),
        ("A.HTM", b"<p>x".to_vec(), Ok(Type::Html)),
        ("a.md", b"# x".to_vec(), Ok(Type::Markdown)),
        ("a.markdown", b"# x".to_vec(), Ok(Type::Markdown)),
        ("a.rs", b"fn main() {}".to_vec(), Ok(Type::Text)),
        // A text claiming to be an image is text: the desk's suffix.
        ("a.png", b"not an image".to_vec(), Ok(Type::Text)),
        ("empty.txt", Vec::new(), Ok(Type::Text)),
        ("a.txt", b"a\0b".to_vec(), Err(Refused::Binary)),
        ("a.bin", vec![0xff, 0xfe, 0x00, 0x01], Err(Refused::Binary)),
        // Never, whatever the content.
        ("run.sh", b"echo hi".to_vec(), Err(Refused::Never("sh".into()))),
        ("x.SVG", b"<svg/>".to_vec(), Err(Refused::Never("svg".into()))),
        ("setup.exe", b"%PDF-1.7".to_vec(), Err(Refused::Never("exe".into()))),
        ("app.desktop", b"[Desktop Entry]".to_vec(), Err(Refused::Never("desktop".into()))),
        ("x.lnk", png.clone(), Err(Refused::Never("lnk".into()))),
        ("C:\\w\\tool.ps1", b"Get-Item".to_vec(), Err(Refused::Never("ps1".into()))),
    ];
    for (name, bytes, want) in cases {
        assert_eq!(sniff(name, &bytes), want, "{name}");
    }
}

fn version(kind: Kind, completeness: Completeness, content: Content, chain: usize) -> Version {
    Version {
        kind,
        completeness,
        status: Status::Latest,
        chain: (0..chain).map(|i| format!("call{i}").into()).collect(),
        at: None,
        content,
        lines: None,
        len: 1,
        confirmed: None,
        seeds: false,
        edit: None,
    }
}

#[test]
fn an_extension_is_its_last_parts() {
    for (name, want) in [
        ("a.TXT", Some("txt")),
        ("/w/x.tar.gz", Some("gz")),
        ("C:\\w\\a.Md", Some("md")),
        (".bashrc", None),
        ("a.", None),
        ("/w/d.d/file", None),
        ("noext", None),
    ] {
        assert_eq!(extension(name).as_deref(), want, "{name}");
    }
}

#[test]
fn a_refusal_says_why() {
    for (r, words) in [
        (Refused::Never("sh".into()), "not opened outside: .sh files can run"),
        (Refused::NotAllowed("docx".into()), "not opened outside: .docx isn't a type the desk opens"),
        (Refused::Binary, "not opened outside: unknown binary content"),
        (Refused::NotTheFile, "not opened outside: only lines of the file are here, not the file"),
        (Refused::NotKept, "not opened outside: its bytes aren't kept"),
        (Refused::NotAFile, "not opened outside: not a regular file"),
        (Refused::Disagrees(Type::Png), "not opened outside: its content is png, not its extension's"),
        (Refused::Large, "not opened outside: too large to check"),
        (Refused::NoRoom, "not opened outside: temporary copies are full (256 MiB)"),
        (Refused::Io("no fresh name".into()), "not opened outside: no fresh name"),
    ] {
        assert_eq!(r.words(), words);
    }
}

#[test]
fn only_a_complete_write_or_projection_kept_is_the_file() {
    let kept = Content::Kept(SourceId::of(1));
    assert_eq!(wire(&version(Kind::WritePayload, Completeness::Complete, kept, 1)), Ok(()));
    assert_eq!(wire(&version(Kind::EditProjection, Completeness::Complete, kept, 3)), Ok(()));
    assert_eq!(wire(&version(Kind::WritePayload, Completeness::Complete, Content::Empty, 1)), Ok(()));
    for (kind, c) in [
        (Kind::ReadSnapshot, Completeness::Complete),
        (Kind::ReadSnapshot, Completeness::Partial),
        (Kind::WritePayload, Completeness::Partial),
        (Kind::WritePayload, Completeness::Excerpt),
        (Kind::EditProjection, Completeness::Excerpt),
    ] {
        assert_eq!(wire(&version(kind, c, kept, 1)), Err(Refused::NotTheFile), "{kind:?} {c:?}");
    }
    for content in [Content::Lost, Content::Gone] {
        assert_eq!(wire(&version(Kind::WritePayload, Completeness::Complete, content, 1)), Err(Refused::NotKept), "{content:?}");
    }
    assert_eq!(caveat(&version(Kind::WritePayload, Completeness::Complete, kept, 1)), None);
    assert_eq!(
        caveat(&version(Kind::EditProjection, Completeness::Complete, kept, 3)).as_deref(),
        Some("opens the reconstruction from the agent's write and 2 edits; disk state unverified")
    );
    assert_eq!(
        caveat(&version(Kind::EditProjection, Completeness::Complete, kept, 2)).as_deref(),
        Some("opens the reconstruction from the agent's write and 1 edit; disk state unverified")
    );
}

#[test]
fn the_html_action_says_what_it_runs() {
    assert_eq!(action("/w/a.md", false), ("Open outside", None));
    let (words, beside) = action("/w/Page.HTML", false);
    assert_eq!(words, "Open in browser…");
    assert_eq!(beside.as_deref(), Some("Runs its scripts and may load from the network. Files it links to aren't included."));
    let (_, beside) = action("/w/a.htm", true);
    assert_eq!(
        beside.as_deref(),
        Some("Runs its scripts and may load from the network. Opens the file on this machine; it may load files next to it.")
    );
}

/// A local original opens in place only if it is a regular file, its own
/// extension is on the allowlist and its content agrees.
#[test]
fn a_local_original_needs_its_extension_and_its_content_to_agree() {
    let d = dir("local");
    let png = image(image::ImageFormat::Png);
    let files: Vec<(&str, Vec<u8>, Result<Type, Refused>)> = vec![
        ("a.pdf", b"%PDF-1.7".to_vec(), Ok(Type::Pdf)),
        ("a.png", png.clone(), Ok(Type::Png)),
        ("a.jpeg", image(image::ImageFormat::Jpeg), Ok(Type::Jpeg)),
        ("a.txt", b"text".to_vec(), Ok(Type::Text)),
        ("a.md", b"# md".to_vec(), Ok(Type::Markdown)),
        ("a.html", b"<p>x".to_vec(), Ok(Type::Html)),
        ("b.png", b"text".to_vec(), Err(Refused::Disagrees(Type::Text))),
        ("c.txt", png.clone(), Err(Refused::Disagrees(Type::Png))),
        ("d.pdf", png.clone(), Err(Refused::Disagrees(Type::Png))),
        ("e.txt", b"a\0b".to_vec(), Err(Refused::Binary)),
        ("f.sh", b"echo".to_vec(), Err(Refused::Never("sh".into()))),
        ("g.svg", b"<svg/>".to_vec(), Err(Refused::Never("svg".into()))),
        ("h.docx", b"PK".to_vec(), Err(Refused::NotAllowed("docx".into()))),
        ("noext", b"text".to_vec(), Err(Refused::NotAllowed(String::new()))),
        ("i.rs", b"fn x() {}".to_vec(), Err(Refused::NotAllowed("rs".into()))),
    ];
    for (name, bytes, want) in files {
        let p = d.join(name);
        fs::write(&p, bytes).unwrap();
        assert_eq!(local(&p), want, "{name}");
    }
    // Its size checked before it is read: up to LOCAL_CHECK_MAX (sparse
    // zeros, so binary), not a byte more.
    let at = |n: u64, name: &str| {
        let p = d.join(name);
        File::create(&p).unwrap().set_len(n).unwrap();
        local(&p)
    };
    assert_eq!(at(LOCAL_CHECK_MAX, "most.txt"), Err(Refused::Binary));
    assert_eq!(at(LOCAL_CHECK_MAX + 1, "over.txt"), Err(Refused::Large));
    // And as read: a file grown since is bounded.
    assert_eq!(read_most(&b"abcd"[..], 4), Ok(b"abcd".to_vec()));
    assert_eq!(read_most(&b"abcde"[..], 4), Err(Refused::Large));
    fs::create_dir(d.join("folder.txt")).unwrap();
    assert_eq!(local(&d.join("folder.txt")), Err(Refused::NotAFile));
    assert!(matches!(local(&d.join("missing.txt")), Err(Refused::Io(_))));
    // A link, even to an allowed file, is not opened in place.
    if link(&d.join("a.txt"), &d.join("link.txt")) {
        assert_eq!(local(&d.join("link.txt")), Err(Refused::NotAFile));
    }
    let _ = fs::remove_dir_all(&d);
}

/// Where copies go is read from this process's environment: absolute.
#[test]
fn the_copies_folder_is_this_processs() {
    assert_eq!(root(), root_in(|k| std::env::var_os(k)));
    assert!(root().is_some_and(|r| r.is_absolute() && r.ends_with("open")), "{:?}", root());
}

/// A symbolic link at `to` naming `target`, made (said so: CI keeps the
/// opener tests' output) or the test fails. Only a Windows user without
/// the privilege may pass over them, asking to (`SYNAPS_TEST_NO_LINKS`);
/// CI never does.
fn link(target: &Path, to: &Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, to);
    #[cfg(windows)]
    let made = if target.is_dir() { std::os::windows::fs::symlink_dir(target, to) } else { std::os::windows::fs::symlink_file(target, to) };
    match made {
        Ok(()) => {
            eprintln!("LINK made: {} -> {}", to.display(), target.display());
            true
        }
        Err(e) if cfg!(windows) && std::env::var_os("SYNAPS_TEST_NO_LINKS").is_some() => {
            eprintln!("SKIP a link (SYNAPS_TEST_NO_LINKS): {e}");
            false
        }
        Err(e) => panic!("a link at {}: {e}", to.display()),
    }
}

#[test]
fn a_copys_name_is_sanitised_random_and_the_desks_suffix() {
    assert_eq!(file_name("/w/docs/Report Q3.final.pdf", Type::Pdf, 0xab), "ReportQ3.final-000000ab.pdf");
    assert_eq!(file_name("../../etc/passwd", Type::Text, 1), "passwd-00000001.txt");
    assert_eq!(file_name("C:\\x\\..\\a.exe", Type::Text, 2), "a-00000002.txt");
    assert_eq!(file_name("\u{202e}gnp.exe", Type::Png, 3), "gnp-00000003.png", "a bidi override is gone");
    assert_eq!(file_name("a\u{7}\nb.md", Type::Markdown, 4), "ab-00000004.md", "controls gone");
    assert_eq!(file_name(".bashrc", Type::Text, 5), "bashrc-00000005.txt", "never hidden");
    assert_eq!(file_name("...", Type::Text, 6), "file-00000006.txt");
    assert_eq!(file_name("日本語.html", Type::Html, 7), "file-00000007.html");
    let long = file_name(&format!("{}.txt", "x".repeat(300)), Type::Text, 8);
    assert_eq!(long, format!("{}-00000008.txt", "x".repeat(NAME_MAX)));
    for name in ["ReportQ3.final-000000ab.pdf", "a-00000002.txt", "file-ffffffff.webp", &long] {
        assert!(ours(name), "{name}");
    }
    for name in ["notes.txt", "a-1234567.txt", "a-ABCDEF12.txt", ".x-12345678.txt", "a-12345678.exe", "-12345678.txt", "a b-12345678.txt"] {
        assert!(!ours(name), "{name}");
    }
    assert!(!ours(&format!("{}-12345678.txt", "x".repeat(NAME_MAX + 1))));
}

#[test]
fn the_copies_folder_is_the_users_cache() {
    let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.into());
    if cfg!(windows) {
        assert_eq!(root_in(env(&[("LOCALAPPDATA", "C:\\L")])), Some(PathBuf::from("C:\\L\\synaps-desktop\\cache\\open")));
        assert_eq!(root_in(env(&[("LOCALAPPDATA", "rel")])), None, "never a relative folder");
    } else if cfg!(target_os = "macos") {
        assert_eq!(root_in(env(&[("HOME", "/u")])), Some(PathBuf::from("/u/Library/Caches/synaps-desktop/open")));
    } else {
        assert_eq!(root_in(env(&[("XDG_CACHE_HOME", "/c"), ("HOME", "/u")])), Some(PathBuf::from("/c/synaps-desktop/open")));
        assert_eq!(root_in(env(&[("XDG_CACHE_HOME", "rel"), ("HOME", "/u")])), Some(PathBuf::from("/u/.cache/synaps-desktop/open")));
        assert_eq!(root_in(env(&[])), None);
    }
}

/// Whether `path` is this user's only: Unix, its mode is `mode` and it is
/// this user's; Windows, a protected DACL allowing this user alone.
fn private(path: &Path, mode: u32) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::symlink_metadata(path).unwrap();
        let _ = mode;
        m.mode() & 0o777 == mode && m.uid() == unsafe { libc::geteuid() }
    }
    #[cfg(windows)]
    {
        use crate::recall::win::acl;
        let _ = mode;
        let me = acl::Sid::of_this_process().unwrap();
        let sd = acl::descriptor(path).unwrap();
        acl::allows_only(sd.0, &me).unwrap()
    }
}

/// On every OS: the folder for all instances, the instance's own and each
/// copy are this user's only; the copy holds the bytes.
#[test]
fn the_copies_and_their_folders_are_this_users_only() {
    let d = dir("private");
    let root = d.join("cache").join("open");
    let mut t = Temps::new(&root).expect("its folder");
    assert!(private(&root, 0o700), "the folder for all");
    assert!(private(t.dir(), 0o700), "the instance's");
    let p = t.copy("/w/a.md", Type::Markdown, b"# hi", SystemTime::now()).expect("a copy");
    assert_eq!(p.parent(), Some(t.dir()));
    assert!(ours(&p.file_name().unwrap().to_string_lossy()), "{}", p.display());
    assert!(private(&p, 0o600), "the copy");
    assert_eq!(fs::read(&p).unwrap(), b"# hi");
    // A folder for all left open to others is not used.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let open = d.join("open-root");
        fs::create_dir(&open).unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Temps::new(&open).is_err(), "a folder open to others");
    }
    // Windows: a folder for all that was there is checked as one made is,
    // its owner and DACL through a handle to it.
    #[cfg(windows)]
    {
        use crate::recall::win::acl;
        let me = acl::Sid::of_this_process().unwrap();
        let made = |name: &str, sddl: Option<String>| {
            let p = d.join(name);
            fs::create_dir(&p).unwrap();
            if let Some(sddl) = sddl {
                acl::set_dacl(&p, &sddl).unwrap();
            }
            p
        };
        // Made plainly: entries inherited from the temp folder's, for
        // others (the system, the administrators).
        let plain = made("plain-root", None);
        assert!(Temps::new(&plain).is_err(), "inherited entries for others: {}", acl::dacl(&plain).unwrap());
        let everyone = made("everyone-root", Some(format!("D:P(A;OICI;FA;;;{})(A;OICI;FA;;;WD)", me.text)));
        assert!(Temps::new(&everyone).is_err(), "open to Everyone: {}", acl::dacl(&everyone).unwrap());
        let mine = made("mine-root", Some(format!("D:P(A;OICI;FA;;;{})", me.text)));
        drop(Temps::new(&mine).expect("this user's only, there already"));
        // A junction in a folder's place.
        let junction = d.join("junction-root");
        let ok = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&junction).arg(&mine).status().unwrap();
        assert!(ok.success() && fs::symlink_metadata(&junction).is_ok(), "a junction made");
        assert!(Temps::new(&junction).is_err(), "a junction");
        let _ = fs::remove_dir(&junction);
    }
    drop(t);
    let _ = fs::remove_dir_all(&d);
}

/// Each copy is created, never opened: a file already at its name (or a
/// link put there) is left as it is, and the next name is taken.
#[test]
fn a_copy_is_created_exclusively_and_never_through_a_link() {
    let d = dir("exclusive");
    let mut t = Temps::new(&d.join("open")).unwrap();
    let target = d.join("target.txt");
    fs::write(&target, "theirs").unwrap();
    let first = t.dir().join(file_name("a.txt", Type::Text, 1));
    fs::write(&first, "planted").unwrap();
    let mut seq = [1, 1, 2].into_iter();
    let p = t.copy_as("a.txt", Type::Text, b"mine", SystemTime::now(), &mut || seq.next().unwrap()).unwrap();
    assert_eq!(p, t.dir().join(file_name("a.txt", Type::Text, 2)), "past the names taken");
    assert_eq!(fs::read_to_string(&first).unwrap(), "planted", "what was there is left");
    assert_eq!(fs::read_to_string(&p).unwrap(), "mine");
    // A link at the next name, to a file outside: not followed.
    let at = t.dir().join(file_name("b.txt", Type::Text, 3));
    if link(&target, &at) {
        let mut seq = [3, 4].into_iter();
        let p = t.copy_as("b.txt", Type::Text, b"mine", SystemTime::now(), &mut || seq.next().unwrap()).unwrap();
        assert_eq!(p, t.dir().join(file_name("b.txt", Type::Text, 4)));
        assert_eq!(fs::read_to_string(&target).unwrap(), "theirs", "the link's target untouched");
    }
    let elsewhere = d.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    // Its folder swapped for a link (Unix: a folder with a file open in
    // it moves): no copy is made.
    #[cfg(unix)]
    {
        let own = t.dir().to_path_buf();
        fs::rename(&own, d.join("moved")).unwrap();
        assert!(link(&elsewhere, &own));
        assert!(t.copy("c.txt", Type::Text, b"mine", SystemTime::now()).is_err(), "a link in its folder's place");
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0, "nothing written through it");
        fs::remove_file(&own).unwrap();
        fs::rename(d.join("moved"), &own).unwrap();
    }
    // A create failing otherwise (Unix: its folder made read-only) is
    // that failure, not a retry under another name.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(t.dir(), fs::Permissions::from_mode(0o500)).unwrap();
        let mut asked = 0;
        let r = t.copy_as("e.txt", Type::Text, b"mine", SystemTime::now(), &mut || {
            asked += 1;
            asked
        });
        fs::set_permissions(t.dir(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(&r, Err(Refused::Io(e)) if e != "no fresh name"), "{r:?}");
        assert_eq!(asked, 1, "one name tried");
    }
    // The folder for all as a link: not used.
    let root_link = d.join("root-link");
    if link(&elsewhere, &root_link) {
        assert!(Temps::new(&root_link).is_err(), "a link for the folder for all");
    }
    drop(t);
    let _ = fs::remove_dir_all(&d);
}

/// All instances' copies stay under the most: past it an instance deletes
/// its own oldest copies past `TEMP_MIN_AGE`, never another's, never a
/// younger one; with no room left, refused.
#[test]
fn copies_stay_under_their_most_on_disk() {
    let d = dir("max");
    let root = d.join("open");
    let mut a = Temps::new(&root).unwrap().with_max(1000);
    let mut b = Temps::new(&root).unwrap().with_max(1000);
    let t0 = SystemTime::now();
    let first = a.copy("a.txt", Type::Text, &[b'a'; 600], t0).unwrap();
    assert_eq!(used(&root).unwrap(), 600);
    assert_eq!(a.copy("b.txt", Type::Text, &[b'b'; 600], t0 + Duration::from_secs(9 * 60)), Err(Refused::NoRoom), "its copy is too young");
    assert!(first.exists());
    let second = a.copy("b.txt", Type::Text, &[b'b'; 600], t0 + TEMP_MIN_AGE).unwrap();
    assert!(!first.exists() && second.exists(), "its oldest, past the age, deleted");
    assert_eq!(used(&root).unwrap(), 600);
    // Another instance's copies count, and are never deleted by this one.
    assert_eq!(b.copy("c.txt", Type::Text, &[b'c'; 500], t0 + HOUR), Err(Refused::NoRoom), "the other's copy is not its own");
    assert!(second.exists());
    b.copy("c.txt", Type::Text, &[b'c'; 400], t0 + HOUR).unwrap();
    assert_eq!(used(&root).unwrap(), 1000, "exactly the most");
    // Its own copy, past the age by now, makes room for its next.
    let third = a.copy("d.txt", Type::Text, &[b'd'; 1], t0 + HOUR).unwrap();
    assert!(!second.exists() && third.exists());
    assert_eq!(used(&root).unwrap(), 401);
    drop((a, b));
    let _ = fs::remove_dir_all(&d);
}

/// A whole GIF of `w` × `h` (its logical screen), one 1×1 frame.
fn gif(w: u8, h: u8) -> Vec<u8> {
    let mut b = b"GIF89a".to_vec();
    b.extend([w, 0, h, 0, 0x80, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff]);
    b.extend([0x21, 0xf9, 4, 1, 0, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3b]);
    b
}

/// A raster of no pixels is no raster: a whole GIF of no width or no
/// height decodes to that size (the decoder doesn't refuse it: Shady
/// #185), and the opener's own check refuses it.
#[test]
fn a_raster_of_no_pixels_is_no_raster() {
    let size = |b: &[u8]| image::ImageReader::with_format(io::Cursor::new(b), image::ImageFormat::Gif).into_dimensions().ok();
    assert_eq!((size(&gif(1, 1)), sniff("a.gif", &gif(1, 1))), (Some((1, 1)), Ok(Type::Gif)));
    for (w, h) in [(0, 1), (1, 0)] {
        assert_eq!(size(&gif(w, h)), Some((w.into(), h.into())), "decoded, {w}×{h}");
        assert_eq!(sniff("a.gif", &gif(w, h)), Err(Refused::Binary), "{w}×{h}");
    }
}

/// Two instances copying at once share the most: one measures only once
/// the other's copy is written, so of two copies that can't both fit, one
/// is refused. Each waits, past its admission and before its write, for
/// the other to get there too (a while, then goes on alone).
#[test]
fn two_instances_copying_at_once_stay_under_the_most() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let d = dir("race");
    let root = d.join("open");
    let inside = std::sync::Arc::new(AtomicUsize::new(0));
    let go = |name: &'static str| {
        let mut t = Temps::new(&root).unwrap().with_max(1000);
        let inside = inside.clone();
        std::thread::spawn(move || {
            let mut r = || {
                inside.fetch_add(1, SeqCst);
                let until = std::time::Instant::now() + Duration::from_millis(500);
                while inside.load(SeqCst) < 2 && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
                random()
            };
            let got = t.copy_as(name, Type::Text, &[b'x'; 600], SystemTime::now(), &mut r);
            (t, got)
        })
    };
    let (a, b) = (go("a.txt"), go("b.txt"));
    let ((ta, ra), (tb, rb)) = (a.join().unwrap(), b.join().unwrap());
    let on_disk = used(&root).unwrap();
    assert!(on_disk <= 1000, "{on_disk} B on disk: {ra:?} {rb:?}");
    assert!(ra.is_ok() != rb.is_ok() && [&ra, &rb].iter().any(|r| **r == Err(Refused::NoRoom)), "{ra:?} {rb:?}");
    drop((ta, tb));
    let _ = fs::remove_dir_all(&d);
}

/// A copy deleted to make room frees what it holds now, not what it held
/// when written: one shrunk since (its app saved it) frees less.
#[test]
fn a_copy_changed_since_it_was_written_frees_what_it_holds_now() {
    let d = dir("changed");
    let root = d.join("open");
    let mut a = Temps::new(&root).unwrap().with_max(1000);
    let mut b = Temps::new(&root).unwrap().with_max(1000);
    let t0 = SystemTime::now();
    let first = a.copy("a.txt", Type::Text, &[b'a'; 600], t0).unwrap();
    fs::write(&first, [b'a'; 100]).unwrap();
    b.copy("b.txt", Type::Text, &[b'b'; 500], t0).unwrap();
    assert_eq!(used(&root).unwrap(), 600);
    // Its old copy goes, freeing 100: 500 + 600 is still over.
    assert_eq!(a.copy("c.txt", Type::Text, &[b'c'; 600], t0 + TEMP_MIN_AGE), Err(Refused::NoRoom));
    assert!(!first.exists(), "deleted, and still no room");
    assert_eq!(used(&root).unwrap(), 500);
    // A copy grown since frees what it holds: room for its next.
    let second = a.copy("d.txt", Type::Text, &[b'd'; 100], t0).unwrap();
    fs::write(&second, [b'd'; 400]).unwrap();
    assert_eq!(used(&root).unwrap(), 900);
    a.copy("e.txt", Type::Text, &[b'e'; 500], t0 + TEMP_MIN_AGE).unwrap();
    assert!(!second.exists());
    assert_eq!(used(&root).unwrap(), 1000);
    drop((a, b));
    let _ = fs::remove_dir_all(&d);
}

/// Copies that can't all be counted are no room, never none: an
/// instance's folder that can't be listed (0000), or whose copies can be
/// listed but not measured (0400: names, no `lstat`).
#[cfg(unix)]
#[test]
fn copies_that_cant_be_counted_leave_no_room() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("uncounted");
    let root = d.join("open");
    let mut a = Temps::new(&root).unwrap().with_max(1000);
    let mut b = Temps::new(&root).unwrap();
    b.copy("b.txt", Type::Text, b"b", SystemTime::now()).unwrap();
    for mode in [0o000, 0o400] {
        fs::set_permissions(b.dir(), fs::Permissions::from_mode(mode)).unwrap();
        let got = a.copy("a.txt", Type::Text, b"x", SystemTime::now());
        let counted = used(&root);
        fs::set_permissions(b.dir(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(got, Err(Refused::Io(_))), "{mode:o}: {got:?}");
        assert!(counted.is_err(), "{mode:o}: {counted:?}");
    }
    assert_eq!(used(&root).unwrap(), 1);
    drop((a, b));
    let _ = fs::remove_dir_all(&d);
}

/// Room is made by deleting no more than it needs (two old copies, one
/// goes for exactly the most); a copy over the most, nothing held, is
/// refused.
#[test]
fn room_is_made_to_the_byte() {
    let d = dir("room");
    let root = d.join("open");
    let mut a = Temps::new(&root).unwrap().with_max(1000);
    let t0 = SystemTime::now();
    assert_eq!(a.copy("big.txt", Type::Text, &[b'x'; 1001], t0), Err(Refused::NoRoom), "over the most");
    assert_eq!(used(&root).unwrap(), 0);
    let one = a.copy("a.txt", Type::Text, &[b'a'; 300], t0).unwrap();
    let two = a.copy("b.txt", Type::Text, &[b'b'; 300], t0 + Duration::from_secs(1)).unwrap();
    let three = a.copy("c.txt", Type::Text, &[b'c'; 700], t0 + HOUR).unwrap();
    assert!(!one.exists() && two.exists() && three.exists(), "the oldest only");
    assert_eq!(used(&root).unwrap(), 1000);
    drop(a);
    let _ = fs::remove_dir_all(&d);
}

/// Two instances running and a third launching: the sweep leaves the
/// live ones (their locks held) and young ones, and of a dead one older
/// than `SWEEP_AGE` deletes only the desk's own files.
#[test]
fn the_sweep_leaves_live_instances_and_what_isnt_the_desks() {
    let d = dir("sweep");
    let root = d.join("open");
    let now = SystemTime::now();
    let mut a = Temps::new(&root).unwrap();
    let mut b = Temps::new(&root).unwrap();
    let ap = a.copy("a.txt", Type::Text, b"a", now).unwrap();
    let bp = b.copy("b.txt", Type::Text, b"b", now).unwrap();
    // Two dead instances: one with only its copies, one with a file of
    // someone else's beside them.
    let mut dead = Temps::new(&root).unwrap();
    let dp = dead.copy("d.txt", Type::Text, b"d", now).unwrap();
    let dead_dir = dead.dir().to_path_buf();
    drop(dead);
    let mut kept = Temps::new(&root).unwrap();
    let kp = kept.copy("k.txt", Type::Text, b"k", now).unwrap();
    let kept_dir = kept.dir().to_path_buf();
    drop(kept);
    fs::write(kept_dir.join("notes.txt"), "not the desk's").unwrap();
    // A folder that isn't an instance's, and (Unix) a link named like one.
    fs::create_dir(root.join("other")).unwrap();
    fs::write(root.join("other").join("x-12345678.txt"), "x").unwrap();
    let outside = d.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("y-12345678.txt"), "y").unwrap();
    link(&outside, &root.join("i-0-linked"));
    // Young: nothing goes, at 59 minutes either.
    assert_eq!(sweep(&root, Some(a.dir()), now), Swept::default());
    assert_eq!(sweep(&root, Some(a.dir()), now + Duration::from_secs(59 * 60)), Swept::default());
    assert!(dp.exists() && kp.exists());
    // At SWEEP_AGE exactly (the later dead one's): the dead ones only.
    let at = fs::metadata(&kept_dir).unwrap().modified().unwrap().max(fs::metadata(&dead_dir).unwrap().modified().unwrap());
    let later = now + 2 * HOUR;
    assert!(at + SWEEP_AGE < later);
    assert_eq!(sweep(&root, Some(a.dir()), at + SWEEP_AGE), Swept { dirs: 1, files: 2 });
    assert!(ap.exists() && bp.exists(), "the live instances' copies");
    assert!(!dp.exists() && !dead_dir.exists(), "a dead one, gone");
    assert!(!kp.exists() && kept_dir.join("notes.txt").exists(), "only the desk's files of the other");
    assert!(root.join("other").join("x-12345678.txt").exists(), "not an instance's folder");
    assert!(outside.join("y-12345678.txt").exists(), "never through a link");
    // B's lock let go: swept by the next launch.
    drop(b);
    assert_eq!(sweep(&root, Some(a.dir()), later), Swept { dirs: 1, files: 1 });
    assert!(!bp.exists() && ap.exists());
    // A dead one with no lock is swept; one whose lock can't be opened
    // (Unix: unreadable) is left.
    let mut gone = Temps::new(&root).unwrap();
    let gp = gone.copy("g.txt", Type::Text, b"g", now).unwrap();
    let gone_dir = gone.dir().to_path_buf();
    drop(gone);
    fs::remove_file(gone_dir.join(LOCK)).unwrap();
    assert_eq!(sweep(&root, Some(a.dir()), later), Swept { dirs: 1, files: 1 });
    assert!(!gp.exists() && !gone_dir.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut shut = Temps::new(&root).unwrap();
        let sp = shut.copy("s.txt", Type::Text, b"s", now).unwrap();
        let shut_dir = shut.dir().to_path_buf();
        drop(shut);
        fs::set_permissions(shut_dir.join(LOCK), fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(sweep(&root, Some(a.dir()), later), Swept::default());
        assert!(sp.exists());
        fs::set_permissions(shut_dir.join(LOCK), fs::Permissions::from_mode(0o600)).unwrap();
    }
    drop(a);
    let _ = fs::remove_dir_all(&d);
}

/// The first open makes this instance's folder and sweeps what a dead
/// one left; the next is in the same folder. What isn't eligible, or
/// has no folder for copies, is refused before any folder is made.
#[test]
fn an_export_makes_its_folder_and_sweeps_at_the_first() {
    let d = dir("export");
    let root = d.join("open");
    let now = SystemTime::now();
    let temps = Mutex::new(None);
    assert_eq!(export(&temps, Some(&root), "run.sh", b"echo", now), Err(Refused::Never("sh".into())));
    assert_eq!(export(&temps, None, "a.txt", b"a", now), Err(Refused::Io("no folder for copies".into())));
    assert!(!root.exists() && temps.lock().unwrap().is_none(), "nothing made");
    let mut dead = Temps::new(&root).unwrap();
    let dp = dead.copy("d.txt", Type::Text, b"d", now).unwrap();
    drop(dead);
    let later = now + 2 * HOUR;
    let a = export(&temps, Some(&root), "/w/a.md", b"# a", later).unwrap();
    assert_eq!(fs::read(&a).unwrap(), b"# a");
    assert!(!dp.exists(), "the dead one's copy, swept");
    let b = export(&temps, Some(&root), "/w/b.txt", b"b", later).unwrap();
    assert_eq!(a.parent(), b.parent());
    assert_eq!(temps.lock().unwrap().as_ref().map(|t| t.dir().to_path_buf()).as_deref(), a.parent());
    drop(temps);
    let _ = fs::remove_dir_all(&d);
}

/// `f` run at each [`Seam`] while `body` runs (this thread), then taken
/// away.
fn at_seams<T>(f: impl FnMut(Seam, &Path) + 'static, body: impl FnOnce() -> T) -> T {
    BETWEEN.with(|b| *b.borrow_mut() = Some(Box::new(f)));
    let out = body();
    BETWEEN.with(|b| *b.borrow_mut() = None);
    out
}

/// The admission lock, each way its making can go: another instance
/// makes it between this one finding it missing and making it (used, not
/// an error); making it fails otherwise (that failure, not a retry); a
/// link where it would be (refused, nothing made).
#[test]
fn the_admission_lock_is_made_once_whoever_makes_it() {
    use std::cell::Cell;
    use std::rc::Rc;
    let d = dir("admit-lock");
    fs::create_dir_all(&d).unwrap();
    let made = Rc::new(Cell::new(0));
    let m = made.clone();
    let path = d.join(ADMIT);
    let got = at_seams(
        move |seam, p| {
            if seam == Seam::Create {
                m.set(m.get() + 1);
                drop(crate::recall::create_private(p).unwrap());
            }
        },
        || locked(&path),
    );
    assert!(got.is_ok() && made.get() == 1, "{got:?}");
    drop(got);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro = d.join("ro");
        fs::create_dir(&ro).unwrap();
        let r = ro.clone();
        let got = at_seams(
            move |seam, _| {
                if seam == Seam::Create {
                    fs::set_permissions(&r, fs::Permissions::from_mode(0o500)).unwrap();
                }
            },
            || locked(&ro.join(ADMIT)),
        );
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(got.map(drop).map_err(|e| e.kind()), Err(io::ErrorKind::PermissionDenied));
    }
    let target = d.join("elsewhere");
    fs::write(&target, b"").unwrap();
    let linked = d.join("linked");
    fs::create_dir(&linked).unwrap();
    if link(&target, &linked.join(ADMIT)) {
        let tried = Rc::new(Cell::new(false));
        let t = tried.clone();
        let got = at_seams(move |seam, _| t.set(t.get() || seam == Seam::Create), || locked(&linked.join(ADMIT)));
        assert!(got.is_err() && !tried.get(), "a link: {got:?}");
    }
    let _ = fs::remove_dir_all(&d);
}

/// A copy deleted while copies are counted (outside the lock: the user,
/// or the app it was opened in) is passed over, not an error.
#[test]
fn a_copy_gone_while_counted_is_passed_over() {
    let d = dir("gone");
    let root = d.join("open");
    let mut a = Temps::new(&root).unwrap().with_max(1000);
    let mut b = Temps::new(&root).unwrap();
    let theirs = b.copy("b.txt", Type::Text, &[b'b'; 600], SystemTime::now()).unwrap();
    let t = theirs.clone();
    let got = at_seams(
        move |seam, p| {
            if seam == Seam::Measure && p == t {
                let _ = fs::remove_file(p);
            }
        },
        || a.copy("a.txt", Type::Text, &[b'a'; 600], SystemTime::now()),
    );
    assert!(got.is_ok() && !theirs.exists(), "{got:?}");
    assert_eq!(used(&root).unwrap(), 600);
    drop((a, b));
    let _ = fs::remove_dir_all(&d);
}
