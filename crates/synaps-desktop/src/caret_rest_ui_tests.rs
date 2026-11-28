//! Every text field's caret rests (#98's `theme::CURSOR_BLINK`): focused,
//! it blinks, 500 ms on and 500 ms off, for 10 s after the last key, click
//! or focus, then rests on, drawn, and the window asks for no frame until
//! something happens. A key, a click in the field or the focus arriving
//! blinks it again, from on. #98 showed it for the composer (`split_tests`'
//! `a_focused_composers_caret_rests_on_after_ten_seconds`); here every other
//! owner of [`AppView::text_fields`]: Settings' find, value and colour
//! fields; the palette, the rail's find and the rename row; a card's line
//! field and the secret field; a D8 draft's field; and the composer as the
//! focus comes back to it. Each is a kit `InputState` or `TextareaState`
//! under the one policy: a field that drew a frame at rest (a value set
//! each frame, a timer of its own) would fail here.

use std::time::{Duration, Instant};

use gpui_kit::component::Theme;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext};
use serde_json::json;

use super::answer_tests::{arm, ask_live, card, heard, show};
use super::keys_tests::{at_rest, press};
use super::settings_continuity_tests::{NARROW, click, find, page};
use super::{motion_level, open_at, settle};
use crate::app::AppView;

/// How long a caret blinks after the last thing it heard, then rests.
const BLINKS: Duration = Duration::from_secs(10);
/// A step of the test's clock: a tenth of a blink's half.
const STEP: Duration = Duration::from_millis(50);

/// `dt` at rest on the test's clock, timer by timer with the motion clock
/// at each deadline (`split_tests`' `idle_step`), then the frame the
/// window asked for, if it asked.
fn step(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, dt: Duration) {
    let (t0, at) = (cx.executor().now(), view.read_with(cx, |v, _| v.fx.clock()));
    let _end = cx.executor().timer(dt);
    loop {
        cx.dispatcher.advance_clock_to_next_timer();
        let t = cx.executor().now() - t0;
        view.read_with(cx, |v, _| v.fx.set_clock(at + t));
        cx.run_until_parked();
        if t >= dt {
            break;
        }
    }
    cx.update_window(w, |_, w, cx| w.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
}

/// Whether the last frame drew a caret: a thin quad of the caret's colour,
/// anywhere (one at most: only the focused field draws one).
fn caret_on(cx: &mut TestAppContext, w: AnyWindowHandle) -> bool {
    let n = cx
        .update_window(w, |_, win, cx| {
            let (ink, s) = (Theme::global(cx).colors.caret, win.scale_factor());
            win.painted_quads()
                .iter()
                .filter(|q| q.background.as_solid() == Some(ink))
                .filter(|q| q.bounds.size.width.0 / s <= 3. && q.bounds.size.height.0 / s >= 8.)
                .count()
        })
        .expect("the window");
    assert!(n <= 1, "one caret at most: {n}");
    n == 1
}

/// `n` steps at rest: the frames drawn, and at each step whether a caret
/// was drawn.
fn watch(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, n: usize) -> (u64, Vec<bool>) {
    let f0 = view.read_with(cx, |v, _| v.fx.frames());
    let seen = (0..n)
        .map(|_| {
            step(cx, w, view, STEP);
            caret_on(cx, w)
        })
        .collect();
    (view.read_with(cx, |v, _| v.fx.frames()) - f0, seen)
}

/// From what just happened: the caret on at once, blinking for [`BLINKS`]
/// (a frame a blink; its last second still blinking), then at rest for
/// 20 s more: on, drawn, and no frame asked for.
fn blinks_then_rests(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, what: &str) {
    let steps = (BLINKS.as_millis() / STEP.as_millis()) as usize;
    let (n, seen) = watch(cx, w, view, steps);
    assert!(seen[..5].iter().all(|on| *on), "{what}: the caret starts on: {seen:?}");
    let off = seen.iter().filter(|on| !**on).count();
    assert!((95..=100).contains(&off), "{what}: 500 ms off in each second for 10 s: {off} steps of 50 ms off: {seen:?}");
    assert!(seen[steps - 20..].iter().any(|on| !on), "{what}: still blinking in its tenth second: {seen:?}");
    assert!((20..=28).contains(&n), "{what}: a frame a blink for 10 s (and what the trigger drew): {n}");
    let (n, seen) = watch(cx, w, view, 400);
    assert_eq!(n, 0, "{what}: 10 s on, at rest: no frame asked for in 20 s");
    assert!(seen.iter().all(|on| *on), "{what}: the caret rests on, drawn: {seen:?}");
}

/// Whether `e`'s field has the keys.
fn keys<T: gpui_kit::Focusable>(cx: &mut TestAppContext, w: AnyWindowHandle, e: &Entity<T>) -> bool {
    cx.update_window(w, |_, window, cx| e.read(cx).focus_handle(cx).is_focused(window)).expect("the window")
}

/// Text typed into what has the keys, as keys.
fn type_in(cx: &mut TestAppContext, w: AnyWindowHandle, text: &str) {
    VisualTestContext::from_window(w, cx).simulate_input(text);
    cx.run_until_parked();
}

/// The demo window, active, Motion off, its session shown.
fn plain(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>) {
    let (w, view, events) = open_at(cx, NARROW, crate::theme::Panels::default().text_size);
    cx.update_window(w, |_, window, _| window.activate_window()).expect("the window");
    motion_level(cx, &view, crate::motion::Level::Off);
    settle(cx, w, 8);
    (w, view, events)
}

/// Settings' three fields: the find box, a value field (the dash URL) and
/// the accent's hex field. Each, focused by a click, blinks then rests; a
/// key typed into it blinks it again; a click into it again, and the
/// focus moved to the next field, each do too.
#[gpui_kit::test]
fn settings_fields_carets_rest_then_wake(cx: &mut TestAppContext) {
    let pg = page(cx, "caret-rest", NARROW);
    let (w, view) = (pg.w, &pg.view);
    view.update(cx, |v, _| v.app_settings.dash_url = Some("http://localhost:8080".into()));
    click(cx, w, "settings-find");
    let find_box = view.read_with(cx, |v, _| v.settings_find.clone());
    assert!(keys(cx, w, &find_box), "the find box has the keys");
    blinks_then_rests(cx, w, view, "Settings' find, clicked");
    type_in(cx, w, "dash");
    blinks_then_rests(cx, w, view, "Settings' find, a key");
    click(cx, w, "settings-find");
    blinks_then_rests(cx, w, view, "Settings' find, clicked again");

    find(cx, w, "dash_url");
    click(cx, w, "field-dash-url");
    let value = view.read_with(cx, |v, _| v.settings_input.clone());
    assert!(keys(cx, w, &value), "the value field has the keys");
    blinks_then_rests(cx, w, view, "a value field, the focus come to it");
    type_in(cx, w, "/x");
    blinks_then_rests(cx, w, view, "a value field, a key");
    click(cx, w, "field-dash-url");
    assert!(keys(cx, w, &value), "still the value field's keys");
    blinks_then_rests(cx, w, view, "a value field, clicked in");
    press(cx, w, "escape");

    find(cx, w, "accent");
    click(cx, w, "app-accent-pick");
    click(cx, w, "picker-hex");
    let hex = view.read_with(cx, |v, _| v.hex_input.clone());
    assert!(keys(cx, w, &hex), "the hex field has the keys");
    blinks_then_rests(cx, w, view, "the accent's hex field, clicked");
    type_in(cx, w, "#35");
    blinks_then_rests(cx, w, view, "the accent's hex field, a key");
}

/// The window's own fields: the palette (its key), the composer the focus
/// goes back to (Escape), the rename row (F2), and the rail's find (`/`).
/// Each blinks then rests as the focus comes to it, and again at a key.
#[gpui_kit::test]
fn overlay_fields_carets_rest_then_wake(cx: &mut TestAppContext) {
    let (w, view, _events) = plain(cx);
    at_rest(cx, w, &view);
    blinks_then_rests(cx, w, &view, "the composer, focused");
    press(cx, w, crate::app::palette_keys(cfg!(target_os = "macos")).1);
    let palette = view.read_with(cx, |v, _| v.palette_input.clone());
    assert!(keys(cx, w, &palette), "the palette has the keys");
    blinks_then_rests(cx, w, &view, "the palette, opened");
    type_in(cx, w, "spl");
    blinks_then_rests(cx, w, &view, "the palette, a key");
    press(cx, w, "escape");
    let composer = view.read_with(cx, |v, _| v.panes.cur.composer.clone());
    assert!(keys(cx, w, &composer), "Escape: the composer has the keys again");
    blinks_then_rests(cx, w, &view, "the composer, the focus back");
    type_in(cx, w, "hi");
    blinks_then_rests(cx, w, &view, "the composer, a key");

    press(cx, w, "f2");
    let name = view.read_with(cx, |v, _| v.name_input.clone());
    assert!(view.read_with(cx, |v, _| v.model.named.naming) && keys(cx, w, &name), "F2: the rename row, its keys");
    blinks_then_rests(cx, w, &view, "the rename row, opened");
    type_in(cx, w, "-x");
    blinks_then_rests(cx, w, &view, "the rename row, a key");
    press(cx, w, "escape");

    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    settle(cx, w, 8);
    press(cx, w, "/");
    settle(cx, w, 8);
    let rail = view.read_with(cx, |v, _| v.find_input.clone());
    assert!(keys(cx, w, &rail), "/: the rail's find has the keys");
    blinks_then_rests(cx, w, &view, "the rail's find, /");
    type_in(cx, w, "relay");
    blinks_then_rests(cx, w, &view, "the rail's find, a key");
}

/// A card's fields: a form's line field and a secret prompt's field, each
/// clicked on its armed card.
#[gpui_kit::test]
fn card_fields_carets_rest_then_wake(cx: &mut TestAppContext) {
    let (w, view, _events) = super::answer_tests::open(cx, crate::demo::ASKS);
    cx.update_window(w, |_, window, _| window.activate_window()).expect("the window");
    motion_level(cx, &view, crate::motion::Level::Off);
    let form = json!({"question": "Who reviews the migration?", "wait": true, "fields": [
        {"id": "who", "label": "Reviewer", "placeholder": "a name"}]});
    ask_live(cx, w, &view, "toolu_caret", "c5f5ccc", form);
    let (id, ix) = card(cx, &view, "Who reviews the migration?");
    show(cx, w, &view, ix);
    arm(cx, &view, id, true);
    super::answer_tests::click(cx, w, &view, format!("ask-field {id} who"));
    let line = view.read_with(cx, |v, _| {
        let sid = v.card_session().expect("the card's session");
        v.card_drafts[&(sid, "toolu_caret".to_string())].lines["who"].clone()
    });
    assert!(keys(cx, w, &line), "the card's line field has the keys");
    blinks_then_rests(cx, w, &view, "a card's line field, clicked");
    type_in(cx, w, "Ana");
    blinks_then_rests(cx, w, &view, "a card's line field, a key");
    crate::app::pin_arm_clock(None);

    heard(
        cx,
        w,
        &view,
        vec![json!({"ev": "prompt", "request": {"id": 21, "kind": "secret", "title": "Password", "prompt": "The vault's"}})],
    );
    crate::app::pin_arm_clock(Some(Instant::now() + 10 * crate::app::ARM));
    click(cx, w, "card-secret");
    let secret = view.read_with(cx, |v, _| v.panes.cur.secret_input.clone());
    assert!(keys(cx, w, &secret), "a click: the secret field has the keys");
    blinks_then_rests(cx, w, &view, "the secret field, clicked");
    type_in(cx, w, "hunter2");
    blinks_then_rests(cx, w, &view, "the secret field, a key");
    crate::app::pin_arm_clock(None);
}

/// A D8 draft's field: a plan's step label (`r` on the taken plan), in a
/// live turn.
#[gpui_kit::test]
fn a_drafts_field_caret_rests_then_wakes(cx: &mut TestAppContext) {
    let (w, view, _events) = open_at(cx, (1500., 1000.), crate::theme::Panels::default().text_size);
    super::blocks_ui_tests::open_session(cx, w, &view, crate::demo::BLOCKS, crate::tabs::Place::Current);
    at_rest(cx, w, &view);
    motion_level(cx, &view, crate::motion::Level::Off);
    super::blocks_ui_tests::turn(cx, w, &view);
    let ops = json!([{"op": "put", "id": "p", "kind": "plan", "title": "Close the race", "body": {"steps": [
        {"id": "fix", "label": "Fix", "state": "todo"}, {"id": "test", "label": "Test", "state": "todo"}]}}]);
    super::blocks_ui_tests::round(cx, w, &view, &[("toolu_d0", ops, true)]);
    view.update(cx, |v, cx| {
        v.panes.cur.list.scroll_to_end();
        cx.notify();
    });
    cx.run_until_parked();
    super::wait(cx, w, &view, 1000);
    super::drafts_ui_tests::walk_take(cx, w, &view, 0);
    press(cx, w, "r");
    let field = view.read_with(cx, |v, _| v.panes.cur.edit.inputs().0.cloned()).expect("r: the step label's field");
    assert!(keys(cx, w, &field), "the draft's field has the keys");
    blinks_then_rests(cx, w, &view, "a draft's field, r");
    type_in(cx, w, " it");
    blinks_then_rests(cx, w, &view, "a draft's field, a key");
}

/// Nothing focused but the window's root: no caret, and no frame at rest.
#[gpui_kit::test]
fn no_field_focused_draws_no_frame_at_rest(cx: &mut TestAppContext) {
    let (w, view, _events) = plain(cx);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    settle(cx, w, 8);
    // The focus move's own frame, a second at most.
    let _ = watch(cx, w, &view, 20);
    let (n, seen) = watch(cx, w, &view, 400);
    assert_eq!(n, 0, "no field: no frame in 20 s");
    assert!(seen.iter().all(|on| !on), "and no caret");
}
