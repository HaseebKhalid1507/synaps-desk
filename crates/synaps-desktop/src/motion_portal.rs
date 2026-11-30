//! Linux: the OS's reduced-motion preference, read by the app itself from
//! the XDG desktop portal's Settings interface (`org.freedesktop.appearance`
//! `reduced-motion`: `1` reduced, `0` no preference), then followed by its
//! `SettingChanged` signal for the life of the app. Every reading goes to
//! [`crate::motion::os_reading`], kept whether a pinned level lets it reach
//! the kit's flag or not. gpui-base reads the same portal, but it applies a
//! reading only while the flag holds what it last wrote and keeps none it
//! refuses, so after a pin it can't say what the OS says now (Shady #124
//! P2-3). No portal (no session bus, a desktop without one): nothing is
//! read, and gpui-base's word stays.

use std::pin::Pin;

use futures_lite::{Stream, StreamExt as _};
use gpui_kit::{App, AsyncApp};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.portal.Settings";
pub(crate) const NAMESPACE: &str = "org.freedesktop.appearance";
pub(crate) const KEY: &str = "reduced-motion";

/// A `SettingChanged` signal's body: its namespace, key and value, or
/// none for a body of another shape.
pub(crate) type Changed = Option<(String, String, zbus::OwnedVariant)>;

/// The portal's Settings interface as the follower asks it: the session
/// bus's ([`Bus`]), or the tests' own.
pub(crate) trait Portal {
    /// `SettingChanged`'s signals from now on (none: no subscription).
    async fn listen(&self) -> Option<Pin<Box<dyn Stream<Item = Changed>>>>;
    /// `method` (`ReadOne`, `Read`) asked for the motion key: its reply,
    /// none for an error.
    async fn ask(&self, method: &'static str) -> Option<zbus::OwnedVariant>;
}

/// The portal on the session bus.
#[cfg_attr(test, allow(dead_code))]
struct Bus(zbus::Proxy<'static>);

impl Portal for Bus {
    async fn listen(&self) -> Option<Pin<Box<dyn Stream<Item = Changed>>>> {
        let signals = self.0.receive_signal("SettingChanged").await.ok()?;
        Some(Box::pin(signals.map(|m| m.body().deserialize::<(String, String, zbus::OwnedVariant)>().ok())))
    }

    async fn ask(&self, method: &'static str) -> Option<zbus::OwnedVariant> {
        self.0.call(method, &(NAMESPACE, KEY)).await.ok()
    }
}

/// The preference read now and its changes followed (once, at the launch;
/// never under the tests' scheduler, which no platform may wake).
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn follow(cx: &mut App) {
    cx.spawn(async move |cx| {
        let conn = zbus::Connection::session().await.ok()?;
        let proxy = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await.ok()?;
        run(&Bus(proxy), cx).await
    })
    .detach();
}

/// The follower on `portal`: listening first, so a change between the
/// two is not lost; then the preference as it is now; then each change of
/// the motion key, for as long as the portal signals. Every reading goes
/// to [`crate::motion::os_reading`]; a reply or a signal that says
/// nothing of it changes nothing.
pub(crate) async fn run(portal: &impl Portal, cx: &mut AsyncApp) -> Option<()> {
    let mut changes = portal.listen().await?;
    if let Some(r) = read(portal).await {
        cx.update(|cx| crate::motion::os_reading(r, cx));
    }
    while let Some(body) = changes.next().await {
        if let Some((ns, key, value)) = body
            && ns == NAMESPACE
            && key == KEY
            && let Some(r) = reduces(&value)
        {
            cx.update(|cx| crate::motion::os_reading(r, cx));
        }
    }
    Some(())
}

/// The preference as the portal answers it now: `ReadOne` (its version
/// 2), else the older `Read`, whose value is a variant in a variant.
async fn read(portal: &impl Portal) -> Option<bool> {
    let v = match portal.ask("ReadOne").await {
        Some(v) => v,
        None => portal.ask("Read").await?,
    };
    reduces(&v)
}

/// `1`: reduced motion asked for; `0`: no preference.
fn reduces(v: &zbus::Variant<'_>) -> Option<bool> {
    match v {
        zbus::Variant::U32(n) => Some(*n == 1),
        zbus::Variant::Variant(inner) => reduces(inner),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The portal's values, as `ReadOne` gives them and as `Read` wraps
    /// them: 1 reduced, 0 no preference, anything else no reading.
    #[test]
    fn a_portal_reading_is_read_as_the_portal_means_it() {
        let one = zbus::Variant::from(1u32);
        assert_eq!(reduces(&one), Some(true));
        assert_eq!(reduces(&zbus::Variant::from(0u32)), Some(false));
        assert_eq!(reduces(&zbus::Variant::Variant(Box::new(one))), Some(true), "Read's variant in a variant");
        assert_eq!(reduces(&zbus::Variant::from("1")), None, "not a u32: no reading");
    }
}
