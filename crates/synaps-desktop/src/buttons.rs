//! The pointer's buttons as app-control's lane knows them (D2's 6b-3;
//! Shady's plan-6b3 review): which are held, which aren't known, and
//! what each platform's events and X11's one query say of them.
//!
//! G4 (§4.4) holds every call while a button is held, and while any isn't
//! known: unknown is held (Shady #253 B1). The watch starts knowing none
//! of the five GPUI reports ([`Known::START`]). From then, only these
//! say anything, each of the buttons it covers and nothing of the rest:
//! - a press or a release, of its own button: one release isn't all
//!   released;
//! - a move or a leave, as far as its platform's report goes
//!   ([`Platform::report`]): X11's covers left, middle and right, never
//!   back or forward; Wayland's moves cover nothing (GPUI's one-button
//!   field is cleared by any release and by every Enter), its leave all
//!   five (the no-remaining-grab rule);
//! - X11's query of the server's button state ([`x11`]), all five, ordered
//!   after GPUI's queue of events (`AppView::lane_ready`).
//!
//! Nothing else: no frame, call, clock or cached hover. What no source
//! covers stays unknown, however long.

use std::time::Duration;

use gpui_kit::{MouseButton, NavigationDirection};

/// How long X11's query may take, from its ask to its answer taken: the
/// window takes nothing past that deadline (`AppView::lane_answer`). The
/// thread asking gives up by then too, but for [`x11`]'s unbounded steps.
pub(crate) const PROBE_WITHIN: Duration = Duration::from_millis(500);

/// A probe that came to nothing (an event came first, a button it can't
/// tell held, the server unreachable) is asked again only once the pointer
/// has been still this long, and only while a call is held on it.
pub(crate) const PROBE_QUIET: Duration = Duration::from_millis(250);

/// X11's probes in one watch, at most.
pub(crate) const PROBE_TRIES: u32 = 4;

/// A set of the five buttons GPUI reports (`MouseButton`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Buttons(u8);

impl Buttons {
    pub(crate) const NONE: Buttons = Buttons(0);
    pub(crate) const LEFT: Buttons = Buttons(1);
    pub(crate) const RIGHT: Buttons = Buttons(1 << 1);
    pub(crate) const MIDDLE: Buttons = Buttons(1 << 2);
    pub(crate) const BACK: Buttons = Buttons(1 << 3);
    pub(crate) const FORWARD: Buttons = Buttons(1 << 4);
    pub(crate) const ALL: Buttons = Buttons(0b1_1111);
    /// What X11's move and leave say (GPUI's mask helper,
    /// `gpui-pre-linux 0.3.15 x11/event.rs:56`): left, middle, right.
    pub(crate) const LMR: Buttons = Buttons(Self::LEFT.0 | Self::MIDDLE.0 | Self::RIGHT.0);

    pub(crate) const fn of(b: MouseButton) -> Buttons {
        match b {
            MouseButton::Left => Self::LEFT,
            MouseButton::Right => Self::RIGHT,
            MouseButton::Middle => Self::MIDDLE,
            MouseButton::Navigate(NavigationDirection::Back) => Self::BACK,
            MouseButton::Navigate(NavigationDirection::Forward) => Self::FORWARD,
        }
    }

    pub(crate) const fn or(self, o: Buttons) -> Buttons {
        Buttons(self.0 | o.0)
    }

    pub(crate) const fn and(self, o: Buttons) -> Buttons {
        Buttons(self.0 & o.0)
    }

    pub(crate) const fn minus(self, o: Buttons) -> Buttons {
        Buttons(self.0 & !o.0)
    }

    pub(crate) const fn any(self) -> bool {
        self.0 != 0
    }
}

/// An event the watch saw, as far as the buttons go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Saw {
    /// A move, and the button GPUI says is pressed.
    Move(Option<MouseButton>),
    Down(MouseButton),
    Up(MouseButton),
    /// The pointer left the window, and the button GPUI says is pressed.
    Exit(Option<MouseButton>),
}

/// The platform whose events the watch reads (read once, as it starts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Platform {
    /// GPUI's headless platform (the pump's smoke), and in tests its test
    /// platform (`AppView::lane_watch`): no real input, every event one a
    /// test made; a move or a leave is the whole state of the buttons.
    #[default]
    Synthetic,
    X11,
    Wayland,
    /// macOS (whose GPUI names no compositor), and any platform not named.
    Mac,
}

impl Platform {
    /// The platform GPUI's compositor name says.
    pub(crate) fn of(name: &str) -> Platform {
        match name {
            "X11" => Platform::X11,
            "Wayland" => Platform::Wayland,
            "headless" => Platform::Synthetic,
            _ => Platform::Mac,
        }
    }

    /// What `ev` says of the buttons: those it covers, and which of them
    /// are held.
    pub(crate) fn report(self, ev: Saw) -> (Buttons, Buttons) {
        let held = |b: Option<MouseButton>| b.map_or(Buttons::NONE, Buttons::of);
        // RED: main's rule, every event the whole state.
        if let Saw::Down(b) | Saw::Move(Some(b)) | Saw::Exit(Some(b)) = ev {
            return (Buttons::ALL, Buttons::of(b));
        }
        if std::hint::black_box(true) {
            return (Buttons::ALL, Buttons::NONE);
        }
        match (self, ev) {
            (_, Saw::Down(b)) => (Buttons::of(b), Buttons::of(b)),
            (_, Saw::Up(b)) => (Buttons::of(b), Buttons::NONE),
            (Platform::Synthetic, Saw::Move(b) | Saw::Exit(b)) => (Buttons::ALL, held(b)),
            // X11: XI2's mask through GPUI's helper, the first of left,
            // middle, right held: those before it are released, those
            // after it aren't said; nothing held says all three released.
            // Back and forward never.
            (Platform::X11, Saw::Move(b) | Saw::Exit(b)) => match b {
                None => (Buttons::LMR, Buttons::NONE),
                Some(MouseButton::Left) => (Buttons::LEFT, Buttons::LEFT),
                Some(MouseButton::Middle) => (Buttons::LEFT.or(Buttons::MIDDLE), Buttons::MIDDLE),
                Some(MouseButton::Right) => (Buttons::LMR, Buttons::RIGHT),
                Some(b) => (Buttons::of(b), Buttons::of(b)),
            },
            // Wayland: GPUI's one button, cleared by any release and set
            // to none by every Enter (`wayland/client.rs:2404,2570`): a
            // button it says is pressed is, and its none says nothing.
            (Platform::Wayland, Saw::Move(b)) => (held(b), held(b)),
            // The no-remaining-grab rule: the compositor keeps the
            // pointer's focus on the surface a button was pressed on
            // until every button is up, so a leave ends every press of
            // ours, known or not. A compositor's convention, not the
            // protocol's: checked on no real compositor here (6b-3's
            // activation conditions).
            (Platform::Wayland, Saw::Exit(_)) => (Buttons::ALL, Buttons::NONE),
            // macOS: AppKit sends a move only while no button is down (a
            // drag otherwise, which names its button: `gpui-pre-macos
            // 0.3.12 events.rs:298,322`; 0.3.15's source isn't here).
            (Platform::Mac, Saw::Move(None)) => (Buttons::ALL, Buttons::NONE),
            (Platform::Mac, Saw::Move(Some(b))) => (Buttons::of(b), Buttons::of(b)),
            // Its leave always says none pressed: nothing.
            (Platform::Mac, Saw::Exit(_)) => (Buttons::NONE, Buttons::NONE),
        }
    }
}

/// The buttons as the watch knows them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Known {
    /// Known held.
    pub held: Buttons,
    /// Not known: neither held nor released, as far as anything said.
    pub unknown: Buttons,
}

impl Known {
    /// As the watch starts: none known.
    pub(crate) const START: Known = Known { held: Buttons::NONE, unknown: Buttons::ALL };

    /// After `ev`, on `platform`: the buttons it covers, as it says.
    pub(crate) fn saw(self, platform: Platform, ev: Saw) -> Known {
        let (covers, held) = platform.report(ev);
        Known { held: self.held.minus(covers).or(held.and(covers)), unknown: self.unknown.minus(covers) }
    }

    /// Some button isn't known (G4 holds as for a press).
    pub(crate) fn blind(self) -> bool {
        self.unknown.any()
    }
}

/// Whose buttons the watch's events say (Shady #256 B3): the master
/// pointers X11's probe counted; every other platform's one. Kept apart
/// from what the buttons are known to be: no event says it, so none
/// changes it, and admission needs [`Scope::One`] as well as every button
/// known (`Lane::blind`). Ordered by what the count found: an answer's
/// one never undoes another's many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scope {
    /// X11's master pointers, not yet counted (no answer by its deadline
    /// has): no event says whose buttons it saw, however many it covers.
    Uncounted,
    /// One pointer, every event its. On X11, the count as the server
    /// answered: a master pointer added later (a hierarchy change, which
    /// GPUI handles and passes on as no event) isn't seen, so that change
    /// during a watch isn't covered.
    #[default]
    One,
    /// More than one master pointer (X11): GPUI's events don't say whose
    /// they are. For the rest of the watch: only a new watch counts again.
    Many,
}

/// What X11's probe came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Probed {
    /// All five, as the server had them.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "X11's probe alone says it: Linux's"))]
    Known(Buttons),
    /// A button GPUI doesn't report was held (a wheel's 4 to 7, 10 on):
    /// what it would do held is unknown.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "X11's probe alone says it: Linux's"))]
    Partial,
    /// More than one master pointer: GPUI's events don't say which one
    /// they're from (it selects them all, `XIAllMasterDevices`, and drops
    /// the device: `gpui-pre-linux 0.3.15 x11/window.rs:738-745`,
    /// `x11/client.rs:1281-1288`), so no event could keep one master's
    /// buttons apart from another's: not supported. [`Scope::Many`]: the
    /// buttons not known to admission for the rest of the watch, whatever
    /// any event says (Shady #256 B3).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "X11's probe alone says it: Linux's"))]
    ManyPointers,
    /// No answer: no display, no XInput 2, no master pointer, an error,
    /// or not within [`PROBE_WITHIN`].
    Failed,
}

/// XI2's button mask (`XIQueryPointer`: bit n, button n held), as GPUI's
/// five (X11's button numbers: 1 left, 2 middle, 3 right, 8 back, 9
/// forward): [`Probed::Partial`] if any other is held.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn from_xi2(words: &[u32]) -> Probed {
    // RED: not read.
    if !words.is_empty() || words.is_empty() {
        return Probed::Failed;
    }
    let mut held = Buttons::NONE;
    for (w, &word) in words.iter().enumerate() {
        for bit in (0..32).filter(|bit| word & (1 << bit) != 0) {
            held = held.or(match w * 32 + bit {
                1 => Buttons::LEFT,
                2 => Buttons::MIDDLE,
                3 => Buttons::RIGHT,
                8 => Buttons::BACK,
                9 => Buttons::FORWARD,
                _ => return Probed::Partial,
            });
        }
    }
    Probed::Known(held)
}

/// X11's buttons, once, on a connection of its own to `display` (`None`:
/// `$DISPLAY`), within `within`: the one master pointer's. GPUI takes
/// its pointer events from every master pointer, their device dropped
/// (`XIAllMasterDevices`: `gpui-pre-linux 0.3.15 x11/window.rs:738-745`),
/// so with more than one no event could be told apart by master:
/// [`Probed::ManyPointers`], none asked. XInput 2.0 at least: its mask
/// covers every button, where the core protocol's stops at five (no back
/// or forward). Blocking: run on a thread of its own.
///
/// Every step is bounded by `within` but three: a TCP display's host name
/// is resolved by the system's resolver (`getaddrinfo`, its own timeouts);
/// a local socket's `connect` waits if the server's backlog is full; and
/// the authority file is opened and read with ordinary blocking I/O
/// (`get_auth`: `x11rb-protocol 0.13.2 xauth.rs:153-160, 248-251`). Any
/// may hold this thread past `within`, never the window, which takes
/// nothing past its deadline (`AppView::lane_answer`) and closes the
/// probe's channel at it, so an answer later finds no one. Nothing
/// cancels a thread held there: [`PROBE_TRIES`] bounds the probes a watch
/// starts, not how long one lives.
#[cfg(target_os = "linux")]
pub(crate) fn x11(display: Option<&str>, within: Duration) -> Probed {
    x11_by(display, std::time::Instant::now() + within).unwrap_or(Probed::Failed)
}

#[cfg(target_os = "linux")]
fn x11_by(display: Option<&str>, by: std::time::Instant) -> Option<Probed> {
    // RED: not asked.
    if display.is_some() || display.is_none() {
        return None;
    }
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xinput::{self, ConnectionExt as _};
    use x11rb::reexports::x11rb_protocol::parse_display::parse_display;
    use x11rb::reexports::x11rb_protocol::xauth::get_auth;
    use x11rb::rust_connection::RustConnection;

    let dpy = parse_display(display).ok()?;
    let (stream, (family, address)) = dpy.connect_instruction().find_map(|a| x11_open(&a, by))?;
    let (name, data) = get_auth(family, &address, dpy.display).ok().flatten().unwrap_or_default();
    let screen = usize::from(dpy.screen);
    let conn = RustConnection::connect_to_stream_with_auth_info(Bounded { stream, by }, screen, name, data).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    // XI2 requests only after the client says it speaks 2.0.
    if conn.xinput_xi_query_version(2, 0).ok()?.reply().ok()?.major_version < 2 {
        return None;
    }
    let masters = conn.xinput_xi_query_device(xinput::Device::ALL_MASTER).ok()?.reply().ok()?;
    let mut pointers = masters.infos.iter().filter(|d| d.type_ == xinput::DeviceType::MASTER_POINTER);
    let one = pointers.next()?;
    if pointers.next().is_some() {
        return Some(Probed::ManyPointers);
    }
    let r = conn.xinput_xi_query_pointer(root, one.deviceid).ok()?.reply().ok()?;
    Some(from_xi2(&r.buttons))
}

/// `a`'s stream, a TCP one's connect bounded by `by`.
#[cfg(target_os = "linux")]
fn x11_open(
    a: &x11rb::reexports::x11rb_protocol::parse_display::ConnectAddress<'_>,
    by: std::time::Instant,
) -> Option<(x11rb::rust_connection::DefaultStream, (x11rb::reexports::x11rb_protocol::xauth::Family, Vec<u8>))> {
    use std::net::ToSocketAddrs as _;
    use x11rb::reexports::x11rb_protocol::parse_display::ConnectAddress;
    use x11rb::rust_connection::DefaultStream;
    match a {
        ConnectAddress::Hostname(host, port) => {
            let at = (*host, *port).to_socket_addrs().ok()?.next()?;
            let left = by.checked_duration_since(std::time::Instant::now())?;
            DefaultStream::from_tcp_stream(std::net::TcpStream::connect_timeout(&at, left).ok()?).ok()
        }
        ConnectAddress::Socket(_) => DefaultStream::connect(a).ok(),
        _ => None,
    }
}

/// A probe's stream: x11rb's own (non-blocking), its waits ending at `by`
/// (x11rb's would wait for ever). A wait sleeps a millisecond and says
/// ready, which the `Stream` contract allows (a spurious return, not a
/// continuous one): x11rb then reads or writes, and waits again on
/// `WouldBlock`.
#[cfg(target_os = "linux")]
struct Bounded {
    stream: x11rb::rust_connection::DefaultStream,
    by: std::time::Instant,
}

#[cfg(target_os = "linux")]
impl x11rb::rust_connection::Stream for Bounded {
    fn poll(&self, _: x11rb::rust_connection::PollMode) -> std::io::Result<()> {
        let left = self.by.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(left.min(Duration::from_millis(1)));
        Ok(())
    }

    fn read(&self, buf: &mut [u8], fds: &mut Vec<x11rb::utils::RawFdContainer>) -> std::io::Result<usize> {
        self.stream.read(buf, fds)
    }

    fn write(&self, buf: &[u8], fds: &mut Vec<x11rb::utils::RawFdContainer>) -> std::io::Result<usize> {
        self.stream.write(buf, fds)
    }
}

#[cfg(test)]
#[path = "buttons_tests.rs"]
mod tests;
