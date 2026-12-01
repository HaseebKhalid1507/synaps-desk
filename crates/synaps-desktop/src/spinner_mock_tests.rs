//! Trace, Shift and Signal against the mock (spinners/src/engine.js): every
//! pose of each loop at both sizes, needs you's ping and breath, and each
//! change the family draws itself, as the mock's own painter drew them at
//! 1× (`spinners_mock.txt`, written by spinners/prB/golden.mjs). A quad is
//! compared where the app's pen puts it at 1× (edges on the px, at least
//! one) and in the colour it paints (within a byte); a clip by its rect; a
//! sprite (a mark's strokes, the round ring: PR A's, shared) not at all.

use std::time::Duration;

use gpui_kit::{Hsla, Rgba, rgb};

use crate::spinner::{Change, Family, Ink, Outcome, Pat, Prim, Recorder, Show, SpinnerStyle, TICK, Tones, breath_of, set_style};

const MOCK: &str = include_str!("spinners_mock.txt");

fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

/// The harness's colours.
fn ink() -> (Ink, Hsla, Tones) {
    let ink = Ink { mark: hex(0xf0e0d0), ground: hex(0x102030) };
    let tones = Tones { ok: hex(0x20e040), rest: hex(0x808890), err: hex(0xe02020), tone: hex(0x9090a0) };
    (ink, hex(0xe0f0c0), tones)
}

#[derive(Debug, Clone, PartialEq)]
enum Item {
    Quad([i32; 4], [u8; 3]),
    Clip([f32; 4]),
    End,
}

fn parse(items: &str) -> Vec<Item> {
    items
        .split(';')
        .filter(|s| !s.is_empty() && *s != "s")
        .map(|s| match s.as_bytes()[0] {
            b'c' => {
                let v: Vec<f32> = s[1..].split(',').map(|x| x.parse().unwrap()).collect();
                Item::Clip([v[0], v[1], v[2], v[3]])
            }
            b'e' => Item::End,
            _ => {
                let b = s.as_bytes();
                let xywh = std::array::from_fn(|i| b[i] as i32 - 0x68);
                let rgb = std::array::from_fn(|i| u8::from_str_radix(&s[4 + 2 * i..6 + 2 * i], 16).unwrap());
                Item::Quad(xywh, rgb)
            }
        })
        .collect()
}

/// The app's prims as the mock's items: a quad where the pen puts it at 1×.
fn items(prims: &[Prim]) -> Vec<Item> {
    prims
        .iter()
        .filter_map(|p| match p {
            Prim::Quad(x, y, w, h, c) => {
                let (x0, y0) = (x.round(), y.round());
                let (x1, y1) = ((x + w).round().max(x0 + 1.), (y + h).round().max(y0 + 1.));
                let c = Rgba::from(*c);
                let byte = |v: f32| (v * 255.).round().clamp(0., 255.) as u8;
                Some(Item::Quad([x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32], [byte(c.r), byte(c.g), byte(c.b)]))
            }
            Prim::Sprite(..) | Prim::At(..) => None,
            Prim::Clip(x, y, w, h) => Some(Item::Clip([*x, *y, *w, *h])),
            Prim::Unclip => Some(Item::End),
        })
        .collect()
}

fn same(a: &[Item], b: &[Item]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| match (a, b) {
            (Item::Quad(p, c), Item::Quad(q, d)) => p == q && c.iter().zip(d).all(|(x, y)| x.abs_diff(*y) <= 1),
            (Item::Clip(p), Item::Clip(q)) => p.iter().zip(q).all(|(x, y)| (x - y).abs() < 0.002),
            (Item::End, Item::End) => true,
            _ => false,
        })
}

fn pat(s: &str) -> Pat {
    match s {
        "run" => Pat::Run,
        "stream" => Pat::Stream,
        "reconnect" => Pat::Reconnect,
        "queued" => Pat::Queued,
        _ => panic!("{s}"),
    }
}

fn outcome(s: &str) -> Option<Outcome> {
    Some(match s {
        "done" => Outcome::Done,
        "failed" => Outcome::Failed,
        "cancelled" => Outcome::Cancelled,
        "denied" => Outcome::Denied,
        "limit" => Outcome::Limit,
        _ => return None,
    })
}

/// The change a line's `from>to` names, from tick 7 (a start: onto 7
/// ticks on).
fn change_of(what: &str, num: u32) -> Option<Change> {
    let (ink, new, tones) = ink();
    let (from, to) = what.split_once('>')?;
    let (from, to_pat) = (pat(from), outcome(to));
    Some(Change {
        from: Show::Pat(from),
        to: to_pat.map_or_else(|| Show::Pat(pat(to)), Show::Mark),
        old: ink.mark,
        new: if to_pat.is_some() { ink.mark } else { new },
        ground: ink.ground,
        tones,
        old_tick: from.ambient().then_some(7),
        new_tick: to_pat.is_none().then(|| 7 + num),
    })
}

/// What the app draws for a line's `what` at `at` (`None`: a change
/// over by then, its still drawn: the mock's line is past its end).
fn draw(f: &dyn Family, n: f32, what: &str, at: &str) -> Option<Vec<Prim>> {
    let (ink, _, _) = ink();
    let mut r = Recorder::new(1.);
    let num = || at.parse::<u32>().unwrap();
    match what {
        "ping" => f.needs(&mut r, n, Some(num() as f32 / 600.), 0., ink),
        "breath" => f.needs(&mut r, n, None, breath_of(num()), ink),
        "needs" => f.needs(&mut r, n, None, 0., ink),
        _ => match what.split_once('>') {
            None => f.pose(&mut r, n, pat(what), (at != "still").then(num), ink),
            Some((_, to)) => {
                let ch = change_of(what, num()).unwrap();
                let t = if outcome(to).is_some() { Duration::from_millis(num() as u64) } else { TICK * num() };
                if !f.owns(&ch).is_some_and(|len| t < len) {
                    return None;
                }
                f.change(&mut r, n, &ch, t);
            }
        },
    }
    Some(r.prims)
}

/// Every line of the mock's: the app draws it alike.
#[test]
fn trace_shift_and_signal_draw_the_mocks_poses() {
    let mut checked = 0;
    let mut wrong = Vec::new();
    for line in MOCK.lines().filter(|l| !l.starts_with('#')) {
        let (head, body) = line.split_once('|').unwrap();
        let h: Vec<&str> = head.split(' ').collect();
        let style = SpinnerStyle::parse(h[0]).unwrap();
        let n: f32 = h[1].parse().unwrap();
        // A 10 px limit mark: the app's glyph (a bar and its dot) where the
        // mock strokes a cross or writes the bar on; the shared mark's (PR A).
        if n == 10. && h[2].ends_with(">limit") {
            continue;
        }
        set_style(style);
        // A change's length: the family owns it, for the mock's ms.
        if h[3] == "dur" {
            let len = style.family().owns(&change_of(h[2], 0).unwrap()).map(|d| d.as_millis());
            checked += 1;
            if len != Some(body.parse().unwrap()) {
                wrong.push(format!("{head}\n  mock {body} ms\n  app  {len:?}"));
            }
            continue;
        }
        let Some(got) = draw(style.family(), n, h[2], h[3]) else { continue };
        let got = items(&got);
        let want = parse(body);
        checked += 1;
        if !same(&got, &want) {
            wrong.push(format!("{head}\n  mock {want:?}\n  app  {got:?}"));
        }
    }
    set_style(SpinnerStyle::Lock);
    assert!(checked > 2000, "{checked}");
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.iter().take(12).cloned().collect::<Vec<_>>().join("\n"));
}
