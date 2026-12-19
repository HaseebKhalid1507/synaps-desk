//! `--pdf-survival`: documents through the real re-executed desk, headless
//! (file-viewer `p3-pdf-spike.md` G1 on Linux, `scripts/pdf-survival.py`).
//! Each file goes through a window's supervisor thread ([`Service`]): Open,
//! then pages rendered into the box, then the helper's own `/proc` numbers
//! and, after a failure, its exit as the reaper saw it. One JSON line per
//! file, then the parent's own peak: the parent must survive all of it.
//!
//! ```text
//! synaps-desktop --pdf-survival [--pages N] [--box PX] [--scale S] [--fresh] FILE...
//! ```

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::pdf_host::{self, Config, DocBytes, Failure, Job, PdfError, Phase, Reaper, Service, Status};

fn usage() -> i32 {
    eprintln!("usage: synaps-desktop --pdf-survival [--pages N] [--box PX] [--scale S] [--fresh] FILE...");
    2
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
    let (mut pages, mut box_px, mut scale, mut fresh) = (4u32, 1024u16, 2.0f32, false);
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
            f if !f.starts_with("--") => files.push(f.to_string()),
            _ => return usage(),
        }
    }
    if files.is_empty() {
        return usage();
    }
    let (helpers, rasters) = pdf_host::budgets();
    let svc = match Service::start(Config::linux(), Duration::from_secs(20), Reaper::global(), helpers, rasters) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("pdf-survival: {e}");
            return 1;
        }
    };
    let mut worst = 0;
    for (i, f) in files.iter().enumerate() {
        let bytes: Arc<[u8]> = match std::fs::read(f) {
            Ok(b) => b.into(),
            Err(e) => {
                println!("{}", json!({ "file": f, "read": e.to_string() }));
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
        match &open {
            Err(e) => row["open"] = json!(error_name(e)),
            Ok(info) => {
                row["open"] = json!("ok");
                row["pages"] = json!(info.sizes.len());
                row["doc_flags"] = json!(info.flags);
                let (mut ok, mut errors, mut max_ms, mut flags, mut largest) = (0, Vec::new(), 0f64, 0u32, (0u16, 0u16));
                for page in 0..pages.min(info.sizes.len() as u32) {
                    let t = Instant::now();
                    let (tx, rx) = mpsc::channel();
                    svc.send(Job::Render { doc: job(), page, scale, box_w: box_px, box_h: box_px, reply: tx, charge: None });
                    let Ok(r) = rx.recv() else { return 1 };
                    max_ms = max_ms.max(t.elapsed().as_secs_f64() * 1e3);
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
                row["pixel_flags"] = json!(flags);
                row["largest_raster"] = json!([largest.0, largest.1]);
            }
        }
        if let Some(st) = status(&svc) {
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
        reach.close();
        println!("{row}");
    }
    drop(svc);
    let me = pdf_host::proc_status(std::process::id()).unwrap_or_default();
    println!("{}", json!({ "parent": { "vm_hwm_kb": me.vm_hwm_kb, "vm_peak_kb": me.vm_peak_kb, "threads": me.threads } }));
    worst
}
