//! app-control family 5, the sentinel half (DESIGN v4.1 §4.6 "Tests"): a
//! sentinel goes into every surface of the export table the window holds,
//! and is absent from every read, refusal and audit line, derived values
//! included. Its length appears only in a `len` field, and its hash
//! appears nowhere. The desk-local strings (the settings file's path and
//! the test's home) never go either.
//!
//! The surfaces typed into: every pane's composer and secret input, the
//! rail's find and naming rows, Usage's limit, the settings page's find
//! and field, the palette's query, and a pane's Find bar, the user's.
//! Then calls that carry the sentinel as an arg (the caller's own text:
//! its reply may say it back, its audit line may not), and the reads
//! (`state` with the chat list, `commands`, `log`).

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use serde_json::{Value, json};

use super::control_lane_ui_tests::{any, call, turn, window};
use super::settle;
use crate::app::AppView;

/// The sentinel, of a length no other number in a reply or a line has.
fn sentinel() -> String {
    let s = format!("zq{}", "sentinel-7f3a91-".repeat(494)) + "zqxjv";
    assert_eq!(s.len(), SENTINEL_LEN);
    s
}

/// No window size, count, id or clock in these replies is this.
const SENTINEL_LEN: usize = 7911;

/// The sentinel's hashes as `DefaultHasher` (SipHash, the std's) makes
/// them, of the text and of its bytes: decimal and hex.
fn hashes(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut a, mut b) = (DefaultHasher::new(), DefaultHasher::new());
    s.hash(&mut a);
    s.as_bytes().hash(&mut b);
    for h in [a.finish(), b.finish()] {
        out.extend([h.to_string(), format!("{h:x}"), format!("{h:016x}")]);
    }
    out
}

/// Every number equal to the sentinel's length is a `len` field's.
fn lengths_only_in_len(v: &Value, key: &str, path: &str, bad: &mut Vec<String>) {
    match v {
        Value::Number(n) if n.as_u64() == Some(SENTINEL_LEN as u64) && key != "len" => bad.push(path.to_string()),
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| lengths_only_in_len(x, key, &format!("{path}[{i}]"), bad)),
        Value::Object(o) => o.iter().for_each(|(k, x)| lengths_only_in_len(x, k, &format!("{path}.{k}"), bad)),
        _ => {}
    }
}

/// `what` (a reply or a line, as JSON) holds no sentinel, no desk-local
/// path, the sentinel's length only as a `len`, and no hash of it.
fn clean(what: &str, v: &Value, s: &str, local: &[String]) {
    let text = v.to_string();
    assert!(!text.contains("sentinel-7f3a91") && !text.contains("zqxjv"), "{what}: the sentinel, or a piece of it");
    for l in local {
        assert!(!text.contains(l.as_str()), "{what}: a desk-local path, {l}");
    }
    for h in hashes(s) {
        assert!(!text.contains(&h), "{what}: the sentinel's hash, {h}");
    }
    let mut bad = Vec::new();
    lengths_only_in_len(v, "", what, &mut bad);
    assert!(bad.is_empty(), "the sentinel's length outside a `len` field: {bad:?}");
}

/// The sentinel typed into every surface the window holds.
fn type_everywhere(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, s: &str) {
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            for p in v.panes.iter() {
                p.composer.update(cx, |x, cx| x.set_value(s, window, cx));
                p.secret_input.update(cx, |x, cx| x.set_value(s, window, cx));
            }
            for i in [&v.find_input, &v.name_input, &v.limit_input, &v.settings_find, &v.settings_input, &v.palette_input] {
                i.update(cx, |x, cx| x.set_value(s, window, cx));
            }
            v.find_open(window, cx);
            let find = v.panes.cur.search.input.clone().expect("the user's Find bar");
            find.update(cx, |x, cx| x.set_value(s, window, cx));
        })
    })
    .expect("the window");
    settle(cx, w, 8);
    view.read_with(cx, |v, cx| {
        assert_eq!(v.panes.cur.search.input.as_ref().map(|i| i.read(cx).value().len()), Some(s.len()), "Find holds it");
        assert_eq!(v.panes.cur.composer.read(cx).value().len(), s.len(), "the composer holds it");
    });
}

#[gpui_kit::test]
fn a_sentinel_in_every_surface_reaches_no_read_refusal_or_audit_line(cx: &mut TestAppContext) {
    let s = sentinel();
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    type_everywhere(cx, w, &view, &s);
    let settings = crate::theme::settings_path().expect("the test's settings path");
    let local: Vec<String> = [Some(settings.as_path()), settings.parent()].into_iter().flatten().map(|p| p.display().to_string()).collect();
    // The sentinel as an arg: free text, in a verb and in an arg no command
    // has.
    let carried = [
        ("session.open", json!({ "_": [s.clone()], "pane": "p1" })),
        ("pane.split", json!({ "pane": "p1", "side": s.clone() })),
        ("state", json!({ "nope": s.clone() })),
    ];
    for (n, (cmd, args)) in carried.into_iter().enumerate() {
        turn(cx, w, &view, call(cmd, args, g, n as u8 + 1)).expect("answered");
    }
    let reads = [("state", json!({ "sessions": true })), ("commands", json!({ "all": true })), ("log", json!({ "last": 64 }))];
    for (n, (cmd, args)) in reads.into_iter().enumerate() {
        let r = turn(cx, w, &view, call(cmd, args, g, n as u8 + 10)).expect("answered");
        let out = r.outcome.unwrap_or_else(|f| panic!("{cmd}: {f:?}"));
        clean(&format!("{cmd}'s reply"), &out, &s, &local);
    }
    let lines: Vec<Value> = view.read_with(cx, |v, _| v.ctl.as_ref().expect("Any").desk.audit().since(0).map(|l| l.to_json()).collect());
    assert!(lines.len() >= 6, "each call a line: {}", lines.len());
    let lens = lines.iter().filter(|l| l.to_string().contains(&format!("\"len\":{SENTINEL_LEN}"))).count();
    assert!(lens >= 2, "the free-text args are their `len`: {lens}");
    for (i, l) in lines.iter().enumerate() {
        clean(&format!("audit line {i}"), l, &s, &local);
    }
}
