//! `Desk::called`, the answer every read and verb carries (app-control
//! D2's 8a, §5.3's budget): its result moved in, not copied.

use std::sync::Arc;
use std::time::Instant;

use cards_spec::control::frame::{Cmd, DaemonLife, DeskCall};
use cards_spec::control::{DeskId, GrantId, RelayBoot, WindowId};
use serde_json::{Map, Value, json};

use super::Desk;
use crate::control::fence::Fences;
use crate::control::table::Ids;

fn desk() -> Desk {
    Desk::new(DeskId::mint([7; 16]), DaemonLife { boot_id: "b-1".into(), generation: 2, pid: 41 }, Arc::new(Fences::new()), Instant::now())
}

fn call(cmd: &str) -> DeskCall {
    DeskCall {
        request_id: crate::control::tests::rid(8),
        target: None,
        cmd: Cmd::parse(cmd).unwrap(),
        args: Map::new(),
        if_rev: None,
        wait_ms: 0,
        deadline_ms: 5_000,
        window: WindowId::new(1).unwrap(),
        grant: GrantId::mint([9; 8]),
        peer_pid: Some(4242),
    }
}

/// `state` as the desk gets it: a page of tabs, each its own object.
fn state(tabs: u64) -> Value {
    let tabs: Vec<Value> =
        (1..=tabs).map(|t| json!({ "id": format!("t{t}"), "kind": "chat", "label": "a chat", "current": t == 1 })).collect();
    json!({ "window": { "id": "w1", "rev": 7 }, "panes": [{ "id": "p1", "tabs": tabs }] })
}

/// D2's 8a, round 3b (§5.3's budget; #251's span probe on 9 panes × 500
/// tabs: about a quarter of `state`'s turn was the desk's answer after
/// the export, the result copied in it): the result a read or verb
/// answers with is moved into its answer, never copied node by node and
/// the original dropped. Its tabs' array and a tab's label are the same
/// allocations after as before.
#[test]
fn a_calls_result_is_moved_into_its_answer_not_copied() {
    let d = desk();
    let result = state(560);
    let tabs = result["panes"][0]["tabs"].as_array().unwrap().as_ptr();
    let label = result["panes"][0]["tabs"][0]["label"].as_str().unwrap().as_ptr();
    let v = d.called(&call("state"), RelayBoot::mint([3; 16]), 7, Ids::default(), result, false);
    assert_eq!(v["result"]["panes"][0]["tabs"].as_array().map(|t| t.len()), Some(560));
    assert!(std::ptr::eq(v["result"]["panes"][0]["tabs"].as_array().unwrap().as_ptr(), tabs), "the tabs' array copied");
    assert!(std::ptr::eq(v["result"]["panes"][0]["tabs"][0]["label"].as_str().unwrap().as_ptr(), label), "a tab's label copied");
}
