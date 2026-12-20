//! `Desk::called`, the answer every read and verb carries (app-control
//! D2's 8a, §5.3's budget): its result moved in, not copied.

use std::sync::Arc;
use std::time::Instant;

use cards_spec::control::frame::{Called, Cmd, DaemonLife, DeskCall, Life, Reached, Subject};
use cards_spec::control::{DeskId, GrantId, PaneId, RelayBoot, TabId, WindowId};
use serde_json::{Map, Value, json};

use super::Desk;
use crate::control::fence::Fences;
use crate::control::table::{Attach, Failed, Ids, Receipt};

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

/// Round 3b: the answer `called` gives is the one it gave when `Called`
/// was serialized with its result in it, byte for byte, as a value and as
/// the wire's frame (`frame::reply`, its keys sorted): a read's result
/// (`state`, `log`), a verb's receipt (ids, already open, an attach
/// pending or failed: the error a result can carry), replayed or not,
/// and empty results (none, an empty object, an empty array), under a
/// target and none. With and without serde_json's `preserve_order` (the
/// workspace's build, the client's own): the result keeps its key's place.
#[test]
fn a_calls_answer_is_the_bytes_it_was() {
    let d = desk();
    let receipt =
        |ids: Ids, already_open: bool, attach: Attach| Receipt { rev: 9, ids, already_open, attach, ..Receipt::default() }.result();
    let ids = Ids::new(PaneId::new(2), TabId::new(5));
    let results = [
        ("state", state(3)),
        ("state", state(0)),
        ("log", json!([{ "cmd": "pane.split", "outcome": "ok" }, { "cmd": "tab.close", "outcome": { "code": "not_found" } }])),
        ("session.open", receipt(ids, false, Attach::Pending(4))),
        ("session.open", receipt(ids, true, Attach::None)),
        ("session.open", receipt(ids, false, Attach::Failed(Failed::Superseded))),
        ("pane.split", receipt(Ids::new(PaneId::new(3), None), false, Attach::None)),
        ("tab.close", Value::Null),
        ("tab.close", json!({})),
        ("log", json!([])),
    ];
    for (cmd, result) in results {
        for replayed in [false, true] {
            for target in [Ids::default(), ids] {
                let c = call(cmd);
                let relay = RelayBoot::mint([3; 16]);
                let was = serde_json::to_value(Called {
                    request_id: c.request_id.clone(),
                    target: Reached { desk: d.me, window: c.window, pane: target.pane(), tab: target.tab() },
                    rev: 7,
                    result: result.clone(),
                    subject: Subject::Any,
                    grant: c.grant,
                    replayed,
                    life: Life { daemon: d.daemon.clone(), relay_boot: relay, desk_epoch: d.fences.epoch() },
                })
                .unwrap();
                let now = d.called(&c, relay, 7, target, result.clone(), replayed);
                let what = format!("{cmd} {result} replayed {replayed}");
                assert_eq!(serde_json::to_vec(&now).unwrap(), serde_json::to_vec(&was).unwrap(), "{what}");
                let frame = |v: &Value| cards_spec::control::frame::reply(11, Ok(v));
                assert_eq!(frame(&now), frame(&was), "{what}: the wire's frame");
            }
        }
    }
}
