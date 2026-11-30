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

use futures_lite::StreamExt as _;
use gpui_kit::App;

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.portal.Settings";
const NAMESPACE: &str = "org.freedesktop.appearance";
const KEY: &str = "reduced-motion";

/// The preference read now and its changes followed (once, at the launch;
/// never under the tests' scheduler, which no platform may wake).
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn follow(cx: &mut App) {
    cx.spawn(async move |cx| {
        let conn = zbus::Connection::session().await.ok()?;
        let proxy = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await.ok()?;
        // Listening before the first read: a change between the two is
        // not lost.
        let mut changes = proxy.receive_signal("SettingChanged").await.ok()?;
        if let Some(r) = read(&proxy).await {
            cx.update(|cx| crate::motion::os_reading(r, cx));
        }
        while let Some(m) = changes.next().await {
            let Ok((ns, key, value)) = m.body().deserialize::<(String, String, zbus::OwnedVariant)>() else { continue };
            if ns == NAMESPACE
                && key == KEY
                && let Some(r) = reduces(&value)
            {
                cx.update(|cx| crate::motion::os_reading(r, cx));
            }
        }
        Some(())
    })
    .detach();
}

/// The preference as the portal answers it now: `ReadOne` (its version
/// 2), else the older `Read`, whose value is a variant in a variant.
#[cfg_attr(test, allow(dead_code))]
async fn read(proxy: &zbus::Proxy<'_>) -> Option<bool> {
    let v: zbus::OwnedVariant = match proxy.call("ReadOne", &(NAMESPACE, KEY)).await {
        Ok(v) => v,
        Err(_) => proxy.call("Read", &(NAMESPACE, KEY)).await.ok()?,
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
