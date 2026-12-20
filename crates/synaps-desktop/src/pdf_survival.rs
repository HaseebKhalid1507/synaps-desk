//! `--pdf-survival`: documents through the real re-executed desk, headless
//! (file-viewer `p3-pdf-spike.md` G1 on Linux, `scripts/pdf-survival.py`).
//! Each file goes through a window's supervisor thread ([`Service`]): Open,
//! then pages rendered into the box, then the helper's own `/proc` numbers
//! and, after a failure, its exit as the reaper saw it. One JSON line per
//! file, then the parent's own peak: the parent must survive all of it.
//!
//! G6 on Linux (`scripts/pdf-compat.py`) reads the same lines: each page's
//! size, its raster's sides and flags, and what the viewer shows for them
//! ([`shown`]); with `--dump DIR`, each raster too, as a PAM image
//! ([`pam`]), `DIR/STEM.pN.pam` (the file's stem, the page from 0).
//!
//! G7 (`scripts/pdf-packaging.py`): a file whose jobs spawned a helper says
//! how long its start took (`start_ms`: spawn to Hello accepted, the
//! faces' choice included on the process's first); `--fresh` spawns one
//! for each file.
//!
//! ```text
//! synaps-desktop --pdf-survival [--pages N] [--box PX] [--scale S] [--fresh] [--dump DIR] FILE...
//! ```

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::pdf_draw::{card_words, note_words, page_line};
use crate::pdf_host::{self, Config, DocBytes, DocInfo, Failure, Job, PdfError, Phase, Reaper, Service, Status};
use crate::pdf_view::Column;
use crate::pdf_window::{Card, DOC_WIDE};

fn usage() -> i32 {
    eprintln!("usage: synaps-desktop --pdf-survival [--pages N] [--box PX] [--scale S] [--fresh] [--dump DIR] FILE...");
    2
}

/// What the viewer shows for a document whose Open gave `open` and whose
/// pages' rasters said `pages` (`None`: no raster), composed as its view
/// composes it (`pdf_window`, `pdf_draw`): a card if it draws no pages;
/// else its banners, and each page's line, its own flags with the
/// document-wide ones any page said.
pub(crate) fn shown(open: &Result<DocInfo, PdfError>, pages: &[Option<u32>]) -> serde_json::Value {
    match open {
        Err(e) => json!({ "card": card_words(&Card::Failed(e.clone())).0 }),
        Ok(info) if Column::new(&info.sizes).is_none() => json!({ "card": card_words(&Card::Refused).0 }),
        Ok(info) => {
            let wide = pages.iter().flatten().fold(0, |all, f| all | (f & DOC_WIDE));
            let lines: Vec<_> = pages.iter().map(|f| f.and_then(|f| page_line(f | wide))).collect();
            json!({ "banners": note_words(info.flags, 0), "pages": lines })
        }
    }
}

/// A raster `w` × `h`, `rgba`, as a PAM image (Netpbm's, `RGB_ALPHA`).
pub(crate) fn pam(w: u16, h: u16, rgba: &[u8]) -> Vec<u8> {
    let mut out = format!("P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n").into_bytes();
    out.extend_from_slice(rgba);
    out
}

/// Where `--dump` writes page `page` of `file`: `dir/STEM.pPAGE.pam`.
pub(crate) fn dump_path(dir: &Path, file: &str, page: u32) -> PathBuf {
    let stem = Path::new(file).file_stem().unwrap_or_default().to_string_lossy();
    dir.join(format!("{stem}.p{page}.pam"))
}

pub(crate) fn error_name(e: &PdfError) -> String {
    let phase = |p: &Phase| format!("{p:?}").to_lowercase();
    match e {
        PdfError::Doc(c) => format!("doc:{c:?}"),
        PdfError::PageSize(p) => format!("page_size:{p}"),
        PdfError::TooLarge => "too_large".into(),
        PdfError::Helper { failure, allocator } => {
            let f = match failure {
                Failure::Spawn(_) => "spawn".into(),
                Failure::Deadline(p) => format!("deadline:{}", phase(p)),
                Failure::Gone(p) => format!("gone:{}", phase(p)),
                Failure::Violation(_) => "violation".into(),
                Failure::Rejected(_) => "rejected".into(),
                Failure::Cancelled => "cancelled".into(),
                Failure::Mismatch => "mismatch".into(),
            };
            if *allocator { format!("helper:{f}:allocator") } else { format!("helper:{f}") }
        }
        PdfError::Disabled(why) => format!("disabled:{why}"),
        PdfError::Paused => "paused".into(),
        PdfError::Stranded => "stranded".into(),
        PdfError::NoBudget => "no_budget".into(),
        PdfError::NoWork => "no_work".into(),
        PdfError::Closed => "closed".into(),
    }
}

fn status(svc: &Service) -> Option<Status> {
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Status(tx));
    rx.recv_timeout(Duration::from_secs(30)).ok()
}

pub(crate) fn main(args: impl Iterator<Item = String>) -> i32 {
    run(Config::linux(), args, &mut std::io::stdout().lock())
}

/// [`main`] with its helper's settings `cfg`, its lines to `out`.
pub(crate) fn run(cfg: Config, args: impl Iterator<Item = String>, out: &mut dyn Write) -> i32 {
    let (mut pages, mut box_px, mut scale, mut fresh) = (4u32, 1024u16, 2.0f32, false);
    let mut dump = None;
    let mut files = Vec::new();
    let mut args = args;
    while let Some(a) = args.next() {
        let mut num = |what: &str| args.next().and_then(|v| v.parse::<f64>().ok()).ok_or(what.to_string());
        match a.as_str() {
            "--pages" => match num("--pages") {
                Ok(v) if v >= 1.0 => pages = v as u32,
                _ => return usage(),
            },
            "--box" => match num("--box") {
                Ok(v) if (1.0..=4096.0).contains(&v) => box_px = v as u16,
                _ => return usage(),
            },
            "--scale" => match num("--scale") {
                Ok(v) if v > 0.0 && v <= 64.0 => scale = v as f32,
                _ => return usage(),
            },
            "--fresh" => fresh = true,
            "--dump" => match args.next() {
                Some(d) => dump = Some(PathBuf::from(d)),
                None => return usage(),
            },
            f if !f.starts_with("--") => files.push(f.to_string()),
            _ => return usage(),
        }
    }
    if files.is_empty() {
        return usage();
    }
    let (helpers, rasters) = pdf_host::budgets();
    let svc = match Service::start(cfg, Duration::from_secs(20), Reaper::global(), helpers, rasters) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("pdf-survival: {e}");
            return 1;
        }
    };
    let mut worst = 0;
    // Helpers spawned so far: a file whose jobs spawned one reports its start.
    let mut spawned = 0;
    for (i, f) in files.iter().enumerate() {
        let bytes: Arc<[u8]> = match std::fs::read(f) {
            Ok(b) => b.into(),
            Err(e) => {
                let _ = writeln!(out, "{}", json!({ "file": f, "read": e.to_string() }));
                worst = worst.max(1);
                continue;
            }
        };
        // Each job owns its own source (`p3b-source.md` §5).
        let d = DocBytes { doc: i as u32 + 1, gen_: 1, bytes: bytes.clone().into() };
        let job = || DocBytes { doc: d.doc, gen_: d.gen_, bytes: bytes.clone().into() };
        if fresh {
            svc.send(Job::Retire);
        }
        // An explicit retry per document: one hostile file's failures never
        // pause the next. Its control goes through the mailbox, as the
        // viewer's does (`p3b-source.md` §6).
        let mut reach = svc.reach((d.doc, d.gen_));
        reach.retry();
        let t = Instant::now();
        let (tx, rx) = mpsc::channel();
        svc.send(Job::Open(job(), tx));
        reach.sent();
        let Ok(open) = rx.recv() else { return 1 };
        let open_ms = t.elapsed().as_secs_f64() * 1e3;
        let mut row = json!({ "file": f, "bytes": bytes.len(), "open_ms": (open_ms * 10.0).round() / 10.0 });
        let mut failed = open.as_ref().err().is_some_and(|e| matches!(e, PdfError::Helper { .. }));
        // Each page's flags (`None`: no raster), for what the viewer shows.
        let mut each = Vec::new();
        match &open {
            Err(e) => row["open"] = json!(error_name(e)),
            Ok(info) => {
                row["open"] = json!("ok");
                row["pages"] = json!(info.sizes.len());
                row["doc_flags"] = json!(info.flags);
                let (mut ok, mut errors, mut max_ms, mut flags, mut largest) = (0, Vec::new(), 0f64, 0u32, (0u16, 0u16));
                let mut rasters = Vec::new();
                let mut page_ms = Vec::new();
                for page in 0..pages.min(info.sizes.len() as u32) {
                    let t = Instant::now();
                    let (tx, rx) = mpsc::channel();
                    svc.send(Job::Render { doc: job(), page, scale, box_w: box_px, box_h: box_px, reply: tx, charge: None });
                    let Ok(r) = rx.recv() else { return 1 };
                    let ms = t.elapsed().as_secs_f64() * 1e3;
                    max_ms = max_ms.max(ms);
                    page_ms.push((ms * 100.0).round() / 100.0);
                    each.push(r.as_ref().ok().map(|px| px.flags));
                    rasters.push(r.as_ref().ok().map(|px| [px.w, px.h]));
                    match r {
                        Ok(px) => {
                            // The raster is what its reservation says, and no more.
                            let bytes = 4 * px.w as usize * px.h as usize;
                            if px.rgba.len() != bytes || px.charge.bytes() != bytes as u64 {
                                errors.push(json!([page, "raster_size"]));
                                continue;
                            }
                            ok += 1;
                            flags |= px.flags;
                            largest = largest.max((px.w, px.h));
                            if let Some(dir) = &dump
                                && let Err(e) = std::fs::write(dump_path(dir, f, page), pam(px.w, px.h, &px.rgba))
                            {
                                errors.push(json!([page, format!("dump: {e}")]));
                            }
                        }
                        Err(e) => {
                            failed |= matches!(e, PdfError::Helper { .. });
                            errors.push(json!([page, error_name(&e)]));
                        }
                    }
                }
                row["rendered"] = json!(ok);
                row["render_errors"] = json!(errors);
                row["render_ms_max"] = json!((max_ms * 10.0).round() / 10.0);
                row["render_ms"] = json!(page_ms);
                row["pixel_flags"] = json!(flags);
                row["largest_raster"] = json!([largest.0, largest.1]);
                row["sizes"] = json!(info.sizes);
                row["page_flags"] = json!(each);
                row["rasters"] = json!(rasters);
            }
        }
        if let Some(st) = status(&svc) {
            if st.spawns > spawned
                && let Some(d) = st.start
            {
                row["start_ms"] = json!((d.as_secs_f64() * 1e4).round() / 10.0);
            }
            spawned = st.spawns;
            row["spawns"] = json!(st.spawns);
            row["recycles"] = json!(st.recycles);
            if let Some((pid, p, as_limit)) = &st.helper {
                row["helper"] = json!({ "pid": pid, "vm_peak_kb": p.vm_peak_kb, "vm_hwm_kb": p.vm_hwm_kb, "vm_size_kb": p.vm_size_kb, "threads": p.threads, "as_limit": as_limit });
            }
        }
        // After a failure: the exit, once the reaper has seen it (attribution).
        if failed {
            let until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < until {
                match status(&svc) {
                    Some(Status { last_ended: Some((_, Some(how))), slot, .. }) => {
                        row["exit"] = json!(how);
                        row["slot"] = json!(format!("{slot:?}"));
                        break;
                    }
                    Some(Status { slot, .. }) => row["slot"] = json!(format!("{slot:?}")),
                    None => {}
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        row["shown"] = shown(&open, &each);
        reach.close();
        let _ = writeln!(out, "{row}");
    }
    drop(svc);
    let me = pdf_host::proc_status(std::process::id()).unwrap_or_default();
    let _ = writeln!(out, "{}", json!({ "parent": { "vm_hwm_kb": me.vm_hwm_kb, "vm_peak_kb": me.vm_peak_kb, "threads": me.threads } }));
    worst
}

#[cfg(test)]
#[path = "pdf_survival_tests.rs"]
mod tests;
