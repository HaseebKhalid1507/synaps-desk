//! `--pdf-survival`'s lines for G6 (`scripts/pdf-compat.py`): what the
//! viewer shows for a document's flags, each page's raster written as a
//! PAM, and both through [`run`] with the real helper and a scripted one.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::*;
use crate::pdf_proto::{self as proto, Code};
use crate::pdf_test_roles::{self as roles, config};

const XFA: &str = "This is an XFA form: the desk shows the PDF's own pages, which may be a placeholder";
const NEED: &str = "This form asks viewers to draw its values: the desk draws only the ones it saved";
const JA: &str = "Some Japanese text can't be shown: no Japanese font found";
const IMAGE: &str = "Some images may be missing: an image in the PDF couldn't be read";
const ANNOT: &str = "This form has filled-in values or notes the viewer can't draw";

fn doc(flags: u32, pages: usize) -> Result<DocInfo, PdfError> {
    Ok(DocInfo { flags, sizes: vec![(612.0, 792.0); pages] })
}

/// A directory of this test's own, empty.
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("synaps-pdf-survival-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// [`run`] with `cfg` on `args`: its code and its lines.
fn lines(cfg: Config, args: &[&str]) -> (i32, Vec<Value>) {
    let mut out = Vec::new();
    let code = run(cfg, args.iter().map(|a| a.to_string()), &mut out);
    let text = String::from_utf8(out).unwrap();
    (code, text.lines().map(|l| serde_json::from_str(l).unwrap()).collect())
}

#[test]
fn pdf_survival_shown_a_failed_open_is_its_card() {
    assert_eq!(shown(&Err(PdfError::Doc(Code::Password)), &[]), json!({ "card": "This PDF is password-protected" }));
    assert_eq!(shown(&Err(PdfError::Doc(Code::NoPages)), &[Some(0)]), json!({ "card": "This PDF couldn't be opened: it has no pages" }));
}

#[test]
fn pdf_survival_shown_sizes_no_column_takes_are_the_refused_card() {
    let refused = json!({ "card": "This PDF couldn't be shown: its page sizes aren't ones the viewer takes" });
    assert_eq!(shown(&Ok(DocInfo { flags: proto::D_XFA, sizes: vec![(612.0, 792.0), (0.0, 792.0)] }), &[None]), refused);
}

#[test]
fn pdf_survival_shown_banners_and_each_pages_line_with_the_document_wide_flags() {
    let got = shown(
        &doc(proto::D_XFA | proto::D_NEED_APPEARANCES, 4),
        &[Some(proto::P_ANNOT_NOT_DRAWN), Some(proto::P_CJK_JAPAN1 | proto::P_IMAGE_FAILED), None, Some(0)],
    );
    // Japanese (bit 0) is the document's: every page with a raster says it.
    // A page's own (an image, an annotation) stays its own.
    let want = json!({
        "banners": [XFA, NEED],
        "pages": [format!("{JA} · {ANNOT}"), format!("{JA} · {IMAGE}"), null, JA],
    });
    assert_eq!(got, want);
}

#[test]
fn pdf_survival_shown_a_document_wide_flag_two_pages_said_stays_said() {
    let got = shown(&doc(0, 3), &[Some(proto::P_CJK_JAPAN1), Some(proto::P_CJK_JAPAN1), Some(0)]);
    assert_eq!(got, json!({ "banners": [], "pages": [JA, JA, JA] }));
    assert_eq!(shown(&doc(0, 2), &[Some(0), None]), json!({ "banners": [], "pages": [null, null] }));
}

#[test]
fn pdf_survival_pam_is_its_header_then_the_pixels() {
    let px: Vec<u8> = (1..=8).collect();
    let mut want = b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n".to_vec();
    want.extend_from_slice(&px);
    assert_eq!(pam(2, 1, &px), want);
}

#[test]
fn pdf_survival_dump_path_is_the_files_stem_and_the_page() {
    assert_eq!(dump_path(Path::new("/d"), "/x/y/form-a.pdf", 3), Path::new("/d/form-a.p3.pam"));
    assert_eq!(dump_path(Path::new("out"), "b.c.pdf", 0), Path::new("out/b.c.p0.pam"));
}

/// The real helper: each page's size, raster and flags, what the viewer
/// shows, and each raster written where `--dump` says, as it was drawn.
#[test]
fn pdf_survival_reports_and_dumps_each_page_through_the_real_helper() {
    let d = dir("real");
    let file = d.join("two.pdf");
    std::fs::write(&file, roles::pages(&[(200.0, 100.0), (100.0, 200.0)])).unwrap();
    let out = d.join("dump");
    std::fs::create_dir(&out).unwrap();
    let args = ["--pages", "4", "--scale", "1", "--box", "1024", "--dump", out.to_str().unwrap(), file.to_str().unwrap()];
    let (code, rows) = lines(config("helper"), &args);
    assert_eq!(code, 0);
    let r = &rows[0];
    assert_eq!(r["open"], "ok");
    assert_eq!(r["render_errors"], json!([]));
    assert_eq!(r["sizes"], json!([[200.0, 100.0], [100.0, 200.0]]));
    assert_eq!(r["rasters"], json!([[200, 100], [100, 200]]));
    assert_eq!(r["page_flags"], json!([0, 0]));
    assert_eq!(r["shown"], json!({ "banners": [], "pages": [null, null] }));
    for (page, (w, h)) in [(0, (200usize, 100usize)), (1, (100, 200))] {
        let pam = std::fs::read(out.join(format!("two.p{page}.pam"))).unwrap();
        let head = format!("P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n");
        assert_eq!(&pam[..head.len()], head.as_bytes());
        assert_eq!(pam.len(), head.len() + 4 * w * h);
        // The blue square (20 to 120 from the bottom left): its point 50, 50.
        let at = head.len() + 4 * ((h - 50) * w + 50);
        assert_eq!(&pam[at..at + 4], &[0, 0, 255, 255], "page {page}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A raster `--dump` couldn't write is that page's error, and the next
/// still renders.
#[test]
fn pdf_survival_a_dump_not_written_is_its_pages_error() {
    let d = dir("unwritten");
    let file = d.join("one.pdf");
    std::fs::write(&file, roles::pages(&[(100.0, 100.0), (100.0, 100.0)])).unwrap();
    let missing = d.join("missing");
    let args = ["--scale", "1", "--dump", missing.to_str().unwrap(), file.to_str().unwrap()];
    let (code, rows) = lines(config("helper"), &args);
    assert_eq!(code, 0);
    let errs = rows[0]["render_errors"].as_array().unwrap();
    assert_eq!(errs.len(), 2);
    for (page, e) in errs.iter().enumerate() {
        assert_eq!(e[0], page);
        assert!(e[1].as_str().unwrap().starts_with("dump: "), "{e}");
    }
    assert_eq!(rows[0]["rendered"], 2);
    let _ = std::fs::remove_dir_all(&d);
}

/// A scripted helper's flags (`notes`: the document XFA; page 0 Japanese,
/// page 1 an image at its first render, page 2 none): each page's, in
/// order, and the lines the viewer would show.
#[test]
fn pdf_survival_reports_each_pages_flags_and_what_the_viewer_shows() {
    let d = dir("notes");
    let file = d.join("notes.pdf");
    std::fs::write(&file, b"%PDF-1.7 (the fake reads none of it)").unwrap();
    let (code, rows) = lines(config("fake:notes"), &["--pages", "3", file.to_str().unwrap()]);
    assert_eq!(code, 0);
    let r = &rows[0];
    assert_eq!(r["doc_flags"], roles::NOTES_DOC);
    assert_eq!(r["page_flags"], json!([roles::notes_page(0, 1), roles::notes_page(1, 1), roles::notes_page(2, 1)]));
    assert_eq!(r["shown"], json!({ "banners": [XFA], "pages": [JA, format!("{JA} · {IMAGE}"), JA] }));
    let _ = std::fs::remove_dir_all(&d);
}

/// G7: each file whose jobs spawned a helper says how long it took to
/// start; `--fresh` spawns one for each file; a file served by the last
/// file's helper says none.
#[test]
fn pdf_survival_reports_each_helpers_start() {
    let d = dir("starts");
    let file = d.join("any.pdf");
    std::fs::write(&file, b"%PDF-1.7 (the fake reads none of it)").unwrap();
    let f = file.to_str().unwrap();
    let ms = |r: &Value| r["start_ms"].as_f64();
    let slow = roles::SLOW_HELLO.as_secs_f64() * 1e3;
    let (code, rows) = lines(config("fake:slow_hello"), &["--fresh", "--pages", "1", f, f, f]);
    assert_eq!(code, 0);
    assert_eq!(rows.len(), 4, "three files, then the parent");
    for (i, r) in rows[..3].iter().enumerate() {
        assert_eq!(r["spawns"], i + 1);
        let start = ms(r).unwrap_or_else(|| panic!("file {i}: no start_ms: {r}"));
        assert!(start >= slow && start < 5000.0, "file {i}: {start}");
    }
    let (code, rows) = lines(config("fake:slow_hello"), &["--pages", "1", f, f]);
    assert_eq!(code, 0);
    assert!(ms(&rows[0]).is_some_and(|s| s >= slow), "{}", rows[0]);
    assert_eq!(rows[1]["spawns"], 1);
    assert_eq!(ms(&rows[1]), None, "served by the first file's helper: {}", rows[1]);
    let _ = std::fs::remove_dir_all(&d);
}

/// The desk's own entry: [`run`] with its helper's settings, its arguments
/// checked first (nothing is started for a bad one).
#[test]
fn pdf_survival_main_checks_its_arguments_first() {
    assert_eq!(main(["--dump"].into_iter().map(String::from)), 2);
    assert_eq!(main(["--fresh"].into_iter().map(String::from)), 2);
}
