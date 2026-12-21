//! 6b-3: what each platform's events and X11's query say of the buttons
//! (Shady's plan-6b3 review), as rules: one release isn't all released, a
//! report covers what it covers and no more, and what nothing covers stays
//! unknown.

use gpui_kit::{MouseButton, NavigationDirection};

use super::*;

const L: MouseButton = MouseButton::Left;
const M: MouseButton = MouseButton::Middle;
const R: MouseButton = MouseButton::Right;
const BACK: MouseButton = MouseButton::Navigate(NavigationDirection::Back);
const FWD: MouseButton = MouseButton::Navigate(NavigationDirection::Forward);

/// `evs` on `platform`, from the watch's start.
fn after(platform: Platform, evs: &[Saw]) -> Known {
    evs.iter().fold(Known::START, |k, ev| k.saw(platform, *ev))
}

fn known(held: Buttons, unknown: Buttons) -> Known {
    Known { held, unknown }
}

#[test]
fn the_five_are_a_set() {
    let each = [L, R, M, BACK, FWD].map(Buttons::of);
    assert_eq!(each, [Buttons::LEFT, Buttons::RIGHT, Buttons::MIDDLE, Buttons::BACK, Buttons::FORWARD]);
    assert_eq!(each.iter().fold(Buttons::NONE, |a, b| a.or(*b)), Buttons::ALL, "the five are all");
    for (i, a) in each.iter().enumerate() {
        for b in &each[i + 1..] {
            assert_eq!(a.and(*b), Buttons::NONE, "{a:?} {b:?}: apart");
        }
    }
    assert_eq!(Buttons::ALL.minus(Buttons::LEFT).or(Buttons::LEFT), Buttons::ALL);
    assert_eq!(Buttons::LMR, Buttons::LEFT.or(Buttons::MIDDLE).or(Buttons::RIGHT));
    assert!(!Buttons::NONE.any() && Buttons::BACK.any());
    assert!(Known::START.blind() && !Known::default().blind());
}

/// A union holds what either side holds: a button held on both sides is
/// held once, never cancelled out.
#[test]
fn a_union_holds_what_either_side_holds() {
    assert_eq!(Buttons::LEFT.or(Buttons::LEFT), Buttons::LEFT);
    assert_eq!(Buttons::LMR.or(Buttons::LEFT.or(Buttons::BACK)), Buttons::LMR.or(Buttons::BACK));
    assert_eq!(Buttons::ALL.or(Buttons::ALL), Buttons::ALL);
}

#[test]
fn the_platform_is_gpuis_compositor() {
    assert_eq!(Platform::of("X11"), Platform::X11);
    assert_eq!(Platform::of("Wayland"), Platform::Wayland);
    assert_eq!(Platform::of("headless"), Platform::Synthetic);
    assert_eq!(Platform::of(""), Platform::Mac, "macOS's GPUI names none");
}

/// A press or a release says its own button, on every platform, and
/// nothing of the rest.
#[test]
fn a_press_or_a_release_says_its_own_button_alone() {
    for platform in [Platform::Synthetic, Platform::X11, Platform::Wayland, Platform::Mac] {
        for b in [L, R, M, BACK, FWD] {
            let rest = Buttons::ALL.minus(Buttons::of(b));
            assert_eq!(after(platform, &[Saw::Down(b)]), known(Buttons::of(b), rest), "{platform:?} {b:?} down");
            assert_eq!(after(platform, &[Saw::Up(b)]), known(Buttons::NONE, rest), "{platform:?} {b:?} up");
        }
        // A chord as the watch starts, released one by one: blind until
        // something says the rest.
        let k = after(platform, &[Saw::Up(R), Saw::Up(L)]);
        assert!(k.blind() && !k.held.any(), "{platform:?}: two releases aren't all released");
    }
}

/// Chords the watch saw pressed: each release ends its own button only.
#[test]
fn a_chord_ends_button_by_button() {
    for platform in [Platform::Synthetic, Platform::X11, Platform::Wayland, Platform::Mac] {
        let clear = Known::default();
        let k = [Saw::Down(L), Saw::Down(R)].iter().fold(clear, |k, e| k.saw(platform, *e));
        assert_eq!(k.held, Buttons::LEFT.or(Buttons::RIGHT), "{platform:?}");
        let k = k.saw(platform, Saw::Up(L));
        assert_eq!(k, known(Buttons::RIGHT, Buttons::NONE), "{platform:?}: right still held");
        assert_eq!(k.saw(platform, Saw::Up(R)), clear, "{platform:?}: both up");
    }
}

/// X11: GPUI's mask helper names the first of left, middle, right held.
/// Those before it are released, those after it aren't said; none says all
/// three released. Back and forward: never by a move or a leave.
#[test]
fn x11s_move_says_left_middle_right_as_far_as_its_helper_goes() {
    let x = Platform::X11;
    let navs = Buttons::BACK.or(Buttons::FORWARD);
    for ev in [Saw::Move(None), Saw::Exit(None)] {
        assert_eq!(after(x, &[ev]), known(Buttons::NONE, navs), "{ev:?}: back and forward still not known");
    }
    assert_eq!(after(x, &[Saw::Move(Some(L))]), known(Buttons::LEFT, Buttons::ALL.minus(Buttons::LEFT)), "left: the rest unsaid");
    assert_eq!(after(x, &[Saw::Move(Some(M))]), known(Buttons::MIDDLE, Buttons::RIGHT.or(navs)), "middle: left released, right unsaid");
    assert_eq!(after(x, &[Saw::Exit(Some(R))]), known(Buttons::RIGHT, navs), "right: left and middle released");
    // A chord across the watch's start: left, then right, held; the move
    // says left; left's release leaves right not known.
    let k = after(x, &[Saw::Move(Some(L)), Saw::Up(L)]);
    assert!(k.blind() && k.unknown.and(Buttons::RIGHT).any(), "right still not known: {k:?}");
    // A move with none held releases what it covers, and keeps back held.
    let k = after(x, &[Saw::Down(BACK), Saw::Down(L), Saw::Move(None)]);
    assert_eq!(k, known(Buttons::BACK, Buttons::FORWARD), "left released by the move, back still held");
}

/// Wayland (b2, Shady): a move says nothing it isn't sure of. GPUI's one
/// button is cleared by any release and by every Enter's move: its none
/// erases no hold and discharges no unknown. A leave ends every press of
/// ours (the no-remaining-grab rule): all five known released, known
/// holds too.
#[test]
fn waylands_moves_say_only_a_press_and_its_leave_says_all() {
    let wl = Platform::Wayland;
    assert_eq!(after(wl, &[Saw::Move(None)]), Known::START, "a move with none: nothing");
    assert_eq!(after(wl, &[Saw::Move(Some(L))]), known(Buttons::LEFT, Buttons::ALL.minus(Buttons::LEFT)), "its button held, alone");
    // A chord held across the start, partly released, then moved: still
    // not known, however much it moves.
    let k = after(wl, &[Saw::Move(Some(R)), Saw::Up(R), Saw::Move(None), Saw::Move(None)]);
    assert!(k.blind() && !k.held.any(), "{k:?}");
    // A known hold survives a move that says none.
    let k = after(wl, &[Saw::Down(L), Saw::Move(None)]);
    assert_eq!(k.held, Buttons::LEFT, "left still held");
    // The leave: all released, all known; the re-entry's move changes
    // nothing; presses after it are tracked as any.
    let left = after(wl, &[Saw::Down(L), Saw::Exit(Some(L))]);
    assert_eq!(left, Known::default(), "the leave: every press of ours over");
    let back = left.saw(wl, Saw::Move(None));
    assert_eq!(back, Known::default(), "re-entry: nothing");
    let k = [Saw::Down(L), Saw::Down(M), Saw::Up(L)].iter().fold(back, |k, e| k.saw(wl, *e));
    assert_eq!(k, known(Buttons::MIDDLE, Buttons::NONE), "a chord after re-entry: middle still held");
}

/// macOS: a move comes only while no button is down (a drag names its
/// button), so a move with none says all five released; a drag says its
/// own; a leave (always none) says nothing.
#[test]
fn macs_move_with_none_says_all() {
    let mac = Platform::Mac;
    assert_eq!(after(mac, &[Saw::Move(None)]), Known::default());
    assert_eq!(after(mac, &[Saw::Move(Some(FWD))]), known(Buttons::FORWARD, Buttons::ALL.minus(Buttons::FORWARD)));
    assert_eq!(after(mac, &[Saw::Exit(None)]), Known::START, "a leave: nothing");
    assert_eq!(after(mac, &[Saw::Down(L), Saw::Exit(None)]).held, Buttons::LEFT, "a known hold survives a leave");
}

/// The test platform's and the headless one's events are the whole state.
#[test]
fn synthetic_moves_are_the_whole_state() {
    let s = Platform::Synthetic;
    assert_eq!(after(s, &[Saw::Move(None)]), Known::default());
    assert_eq!(after(s, &[Saw::Move(Some(L))]), known(Buttons::LEFT, Buttons::NONE));
    assert_eq!(after(s, &[Saw::Down(R), Saw::Exit(None)]), Known::default());
}

/// XI2's mask: bits 1, 2, 3, 8, 9 are GPUI's five; any other held (bit 0,
/// a wheel's 4 to 7, 10 on, in any word) can't be told.
#[test]
fn an_xi2_mask_is_the_five_or_partial() {
    assert_eq!(from_xi2(&[]), Probed::Known(Buttons::NONE), "no words: none held");
    assert_eq!(from_xi2(&[0, 0]), Probed::Known(Buttons::NONE));
    let each = [(1, Buttons::LEFT), (2, Buttons::MIDDLE), (3, Buttons::RIGHT), (8, Buttons::BACK), (9, Buttons::FORWARD)];
    for (bit, b) in each {
        assert_eq!(from_xi2(&[1 << bit]), Probed::Known(b), "button {bit}");
    }
    assert_eq!(from_xi2(&[(1 << 1) | (1 << 3) | (1 << 9)]), Probed::Known(Buttons::LEFT.or(Buttons::RIGHT).or(Buttons::FORWARD)));
    for bit in [0, 4, 5, 6, 7, 10, 31] {
        assert_eq!(from_xi2(&[1 << bit]), Probed::Partial, "button {bit}");
        assert_eq!(from_xi2(&[(1 << 1) | (1 << bit)]), Probed::Partial, "left and button {bit}");
    }
    assert_eq!(from_xi2(&[1 << 1, 1]), Probed::Partial, "button 32");
    assert_eq!(from_xi2(&[0, 1 << 1]), Probed::Partial, "button 33");
}

/// A listener on the loopback, as X11 display `127.0.0.1:n` (TCP, port
/// 6000 + n). Not a socket path: x11rb reads a display that is one as
/// display 0 and dials `/tmp/.X11-unix/X0` (as GPUI's own connection
/// does), whatever the path.
#[cfg(target_os = "linux")]
fn on_the_loopback() -> (std::net::TcpListener, String) {
    (100..400u16)
        .find_map(|n| std::net::TcpListener::bind(("127.0.0.1", 6000 + n)).ok().map(|l| (l, format!("127.0.0.1:{n}"))))
        .expect("a free port")
}

/// The probe's bound: no display, one that isn't one, and one that accepts
/// and never answers all come to `Failed`, the last within its bound (the
/// thread that asks it ends by then), never later; one that hangs up, at
/// once.
#[cfg(target_os = "linux")]
#[test]
fn x11s_probe_fails_within_its_bound() {
    use std::time::Instant;
    // Bounds long enough for a loaded runner: what's asserted is which side
    // of its bound each answer comes, never how fast a machine is.
    let long = Duration::from_secs(5);
    let t = Instant::now();
    assert_eq!(x11(Some("/nowhere/synaps-buttons-none"), long), Probed::Failed, "no such display");
    assert_eq!(x11(Some("not a display:x.y"), long), Probed::Failed, "a display name that isn't one");
    assert!(t.elapsed() < long, "before its bound: {:?}", t.elapsed());
    // A server that takes the connection and never says a word: failed at
    // its bound, not before; asked on a thread, so a probe with no bound
    // (it never answers) fails this test rather than hanging it.
    let (mute, dpy) = on_the_loopback();
    let within = Duration::from_millis(200);
    let t = Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(x11(Some(&dpy), within)));
    let got = rx.recv_timeout(Duration::from_secs(10)).expect("an answer: the probe is bounded");
    assert_eq!(got, Probed::Failed, "a mute server");
    assert!(t.elapsed() >= within, "at its bound, not before: {:?}", t.elapsed());
    drop(mute);
    // One that hangs up at once: failed then, before its bound (its own
    // wait bounded: no test hangs).
    let (rude, dpy) = on_the_loopback();
    rude.set_nonblocking(true).unwrap();
    let closer = std::thread::spawn(move || {
        let by = Instant::now() + Duration::from_secs(5);
        while Instant::now() < by {
            match rude.accept() {
                Ok((s, _)) => {
                    drop(s);
                    return;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        panic!("the probe never came");
    });
    let t = Instant::now();
    assert_eq!(x11(Some(&dpy), long), Probed::Failed, "a server that hangs up");
    assert!(t.elapsed() < long, "before its bound: {:?}", t.elapsed());
    closer.join().unwrap();
}

/// The fake server's root window, and the major opcode it gives XInput.
#[cfg(target_os = "linux")]
const ROOT: u32 = 0x100;
#[cfg(target_os = "linux")]
const XI: u8 = 131;

/// One probe's connection to a fake X server: the setup, then the probe's
/// requests (QueryExtension, XIQueryVersion, XIQueryDevice, one
/// XIQueryPointer a master pointer) answered as a server whose master
/// pointers hold `masters` (each one's mask words; device ids 2, 4, ...)
/// would, XInput at `version`. Its master keyboard (id 3) holds button 5,
/// which no probe should ever read. Until the probe hangs up: the masks
/// it was asked for, by device.
#[cfg(target_os = "linux")]
fn serve(mut s: impl std::io::Read + std::io::Write, masters: &[Vec<u32>], version: u16) -> Vec<u16> {
    use x11rb::reexports::x11rb_protocol::protocol::{xinput, xproto};
    use x11rb::reexports::x11rb_protocol::x11_utils::Serialize as _;
    const KEYBOARD: u16 = 3;
    // The setup request: 12 bytes, then the auth name and data, each
    // padded to 4.
    let mut head = [0u8; 12];
    s.read_exact(&mut head).unwrap();
    let pad = |n: u16| usize::from(n).div_ceil(4) * 4;
    let mut auth = vec![0; pad(u16::from_ne_bytes([head[6], head[7]])) + pad(u16::from_ne_bytes([head[8], head[9]]))];
    s.read_exact(&mut auth).unwrap();
    let root = xproto::Screen { root: ROOT, ..Default::default() };
    let setup = xproto::Setup {
        status: 1,
        protocol_major_version: 11,
        resource_id_base: 0x0040_0000,
        resource_id_mask: 0x001f_ffff,
        maximum_request_length: u16::MAX,
        roots: vec![root],
        ..Default::default()
    };
    let mut b = setup.serialize();
    let words = u16::try_from((b.len() - 8) / 4).unwrap();
    b[6..8].copy_from_slice(&words.to_ne_bytes());
    s.write_all(&b).unwrap();
    let mut seq: u16 = 0;
    let mut read = Vec::new();
    loop {
        let mut h = [0u8; 4];
        if s.read_exact(&mut h).is_err() {
            return read;
        }
        let mut body = vec![0; usize::from(u16::from_ne_bytes([h[2], h[3]])) * 4 - 4];
        s.read_exact(&mut body).unwrap();
        seq += 1;
        let mut r = match (h[0], h[1]) {
            (xproto::QUERY_EXTENSION_REQUEST, _) => {
                xproto::QueryExtensionReply { sequence: seq, present: true, major_opcode: XI, ..Default::default() }.serialize().to_vec()
            }
            (XI, xinput::XI_QUERY_VERSION_REQUEST) => {
                xinput::XIQueryVersionReply { sequence: seq, major_version: version, ..Default::default() }.serialize().to_vec()
            }
            (XI, xinput::XI_QUERY_DEVICE_REQUEST) => {
                let device = |deviceid, type_| xinput::XIDeviceInfo {
                    deviceid,
                    type_,
                    attachment: 0,
                    enabled: true,
                    name: b"d".to_vec(),
                    classes: vec![],
                };
                let ids = (0..masters.len()).map(|i| u16::try_from(2 + 2 * i).unwrap());
                let mut infos: Vec<_> = ids.map(|id| device(id, xinput::DeviceType::MASTER_POINTER)).collect();
                infos.push(device(KEYBOARD, xinput::DeviceType::MASTER_KEYBOARD));
                xinput::XIQueryDeviceReply { sequence: seq, length: 0, infos }.serialize()
            }
            (XI, xinput::XI_QUERY_POINTER_REQUEST) => {
                // The request's window (4 bytes), then its device.
                let id = u16::from_ne_bytes([body[4], body[5]]);
                read.push(id);
                let buttons = if id == KEYBOARD { vec![1 << 5] } else { masters[usize::from((id - 2) / 2)].clone() };
                xinput::XIQueryPointerReply { sequence: seq, root: ROOT, same_screen: true, buttons, ..Default::default() }.serialize()
            }
            other => panic!("a request the probe doesn't send: {other:?}"),
        };
        // A reply is 32 bytes at least on the wire; x11rb serializes a
        // fixed one's own bytes only.
        r.resize(r.len().max(32), 0);
        let words = u32::try_from((r.len() - 32) / 4).unwrap();
        r[4..8].copy_from_slice(&words.to_ne_bytes());
        s.write_all(&r).unwrap();
    }
}

/// [`serve`] on the loopback (TCP, X11 display `127.0.0.1:n`), once.
#[cfg(target_os = "linux")]
fn fake_x(masters: Vec<Vec<u32>>, version: u16) -> (String, std::thread::JoinHandle<Vec<u16>>) {
    let (l, dpy) = on_the_loopback();
    let server = std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        serve(s, &masters, version)
    });
    (dpy, server)
}

/// X11's probe, against a server that answers: with one master pointer,
/// its mask (never a keyboard's), as GPUI's five or partial; with more
/// than one, none asked, and not supported (GPUI's events don't say whose
/// they are: Shady #256 B3); nothing known from a server with no master
/// pointer or XInput below 2.
#[cfg(target_os = "linux")]
#[test]
fn x11s_probe_reads_its_one_master_pointers_mask() {
    // The masters' masks, XInput's version, the answer, the masks asked
    // for, and what the case is.
    type Case = (Vec<Vec<u32>>, u16, Probed, &'static [u16], &'static str);
    const ONE: &[u16] = &[2];
    let cases: [Case; 8] = [
        (vec![vec![1 << 1]], 2, Probed::Known(Buttons::LEFT), ONE, "one master, left held"),
        (vec![vec![(1 << 3) | (1 << 8)]], 2, Probed::Known(Buttons::RIGHT.or(Buttons::BACK)), ONE, "one, right and back held"),
        (vec![vec![0, 0]], 2, Probed::Known(Buttons::NONE), ONE, "one, none held"),
        (vec![vec![1 << 4]], 2, Probed::Partial, ONE, "one, a wheel's button held"),
        (vec![vec![1 << 1], vec![1 << 1]], 2, Probed::ManyPointers, &[], "two, both holding left"),
        (vec![vec![0], vec![0]], 2, Probed::ManyPointers, &[], "two, none held"),
        (vec![], 2, Probed::Failed, &[], "no master pointer"),
        (vec![vec![0]], 1, Probed::Failed, &[], "XInput 1: its mask is the core one's"),
    ];
    for (masters, version, want, read, what) in cases {
        let (dpy, server) = fake_x(masters, version);
        // A bound long enough for a loaded runner (the bound's own test
        // is the mute server's).
        assert_eq!(x11(Some(&dpy), Duration::from_secs(5)), want, "{what}");
        assert_eq!(server.join().unwrap(), read, "{what}: the masks asked for");
    }
}

/// A local display, `:n`: its socket, abstract first (x11rb's order, as
/// GPUI's own connection's), here the only one.
#[cfg(target_os = "linux")]
#[test]
fn x11s_probe_reaches_a_local_display() {
    use std::os::linux::net::SocketAddrExt as _;
    use std::os::unix::net::{SocketAddr, UnixListener};
    let (l, n) = (400..700u16)
        .find_map(|n| {
            let at = SocketAddr::from_abstract_name(format!("/tmp/.X11-unix/X{n}")).ok()?;
            UnixListener::bind_addr(&at).ok().map(|l| (l, n))
        })
        .expect("a free display");
    let server = std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        serve(s, &[vec![1 << 2]], 2)
    });
    assert_eq!(x11(Some(&format!(":{n}")), Duration::from_secs(5)), Probed::Known(Buttons::MIDDLE));
    assert_eq!(server.join().unwrap(), [2], "its one master's mask");
}
