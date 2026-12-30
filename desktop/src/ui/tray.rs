//! Linux: closing the window leaves Basalt running, with an icon in the system tray that brings it back or quits.
//!
//! GPUI cannot hide a window, so it closes for good and what the app knows and its services wait here until a new one
//! opens with them. Without a tray that shows the icon, closing the window quits.
use super::*;
use basalt_desktop::host::Session;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

enum Ask {
    Open,
    Quit,
}
struct Icon {
    asks: async_channel::Sender<Ask>,
    shown: Arc<AtomicBool>,
}
impl Icon {
    fn item(name: &str, icon: &str, ask: fn() -> Ask) -> ksni::MenuItem<Self> {
        ksni::menu::StandardItem {
            label: name.into(),
            icon_name: icon.into(),
            activate: Box::new(move |icon: &mut Self, _| icon.ask(ask())),
            ..Default::default()
        }
        .into()
    }
    fn ask(&self, ask: Ask) {
        // the app is ending when nobody listens
        let _ = self.asks.try_send(ask);
    }
}
impl ksni::Tray for Icon {
    fn id(&self) -> String {
        basalt_desktop::launcher::ID.into()
    }
    fn title(&self) -> String {
        "Basalt".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [
            include_bytes!("../../assets/app-icon/icons/24x24.png").as_slice(),
            include_bytes!("../../assets/app-icon/icons/48x48.png"),
            include_bytes!("../../assets/app-icon/icons/64x64.png"),
        ]
        .map(pixmap)
        .into()
    }
    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        self.ask(Ask::Open);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            Self::item("Open Basalt", "window", || Ask::Open),
            ksni::MenuItem::Separator,
            Self::item("Quit", "application-exit", || Ask::Quit),
        ]
    }
    fn tray_available(&self) {
        self.shown.store(true, Relaxed);
    }
    fn tray_unavailable(&self, _: ksni::Error) -> bool {
        self.shown.store(false, Relaxed);
        true
    }
}
/// A tray takes its icon as ARGB in network byte order.
fn pixmap(png: &[u8]) -> ksni::Icon {
    let mut image = image::load_from_memory(png).expect("embedded icon").into_rgba8();
    image.pixels_mut().for_each(|p| p.0.rotate_right(1));
    ksni::Icon { width: image.width() as i32, height: image.height() as i32, data: image.into_raw() }
}

/// What goes on without a window.
struct Hidden {
    state: State,
    host: Session,
    bounds: WindowBounds,
    _pump: Task<()>,
}
#[derive(Default)]
struct Tray {
    shown: Arc<AtomicBool>,
    hidden: Option<Hidden>,
}
impl Global for Tray {}

/// Put the icon in the tray and do what it asks.
pub(super) fn start(cx: &mut App) {
    let (asks, asked) = async_channel::unbounded();
    let shown = Arc::<AtomicBool>::default();
    cx.set_global(Tray { shown: shown.clone(), hidden: None });
    cx.spawn(async move |cx| {
        use ksni::TrayMethods;
        shown.store(true, Relaxed);
        let icon = Icon { asks, shown: shown.clone() };
        // the desktop may still be starting: the icon appears once its tray does
        let _icon = match icon.assume_sni_available(true).spawn().await {
            Ok(icon) => icon,
            Err(e) => {
                shown.store(false, Relaxed);
                eprintln!("Basalt has no tray icon: {e}");
                return;
            }
        };
        while let Ok(ask) = asked.recv().await {
            cx.update(|cx| match ask {
                Ask::Open => show(cx),
                Ask::Quit => quit(cx),
            });
        }
    })
    .detach();
}
pub(super) fn is_hidden(cx: &App) -> bool {
    cx.try_global::<Tray>().is_some_and(|t| t.hidden.is_some())
}
/// The window is closing: keep what it shows, if the tray can bring it back.
pub(super) fn keep(window: &Window, cx: &mut App) -> bool {
    if !cx.try_global::<Tray>().is_some_and(|t| t.shown.load(Relaxed)) {
        return false;
    }
    let desktop = cx.try_global::<Closing>().and_then(|c| c.0.upgrade());
    let Some((state, host)) = desktop.and_then(|d| d.update(cx, |ui, _| ui.release())) else { return false };
    let events = host.events.clone();
    let pump = cx.spawn(async move |cx| {
        while let Ok(packet) = events.recv().await {
            cx.update(|cx| {
                let Some(hidden) = &mut cx.global_mut::<Tray>().hidden else { return };
                hidden.state.receive(packet);
                send(&hidden.host, &mut hidden.state);
                if hidden.state.quit {
                    cx.quit()
                }
            });
        }
        cx.update(|cx| cx.quit());
    });
    cx.global_mut::<Tray>().hidden = Some(Hidden { state, host, bounds: window.window_bounds(), _pump: pump });
    true
}
/// Open the window again as it was.
pub(super) fn reopen(cx: &mut App) {
    let Some(hidden) = cx.try_global::<Tray>().is_some().then(|| cx.global_mut::<Tray>().hidden.take()).flatten()
    else {
        return;
    };
    let Hidden { state, host, bounds, _pump } = hidden;
    drop(_pump);
    open(bounds, true, move |window, cx| Desktop::resume(state, host, window, cx), cx);
}
fn quit(cx: &mut App) {
    let free = match &mut cx.global_mut::<Tray>().hidden {
        Some(hidden) => hidden.state.may_quit(),
        None => {
            let desktop = cx.try_global::<Closing>().and_then(|c| c.0.upgrade());
            desktop.is_none_or(|d| d.update(cx, |ui, _| ui.s.may_quit()))
        }
    };
    if free {
        cx.quit()
    } else {
        // the question is in the window
        show(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Ask, AtomicBool, Icon, Relaxed, pixmap};

    #[test]
    fn the_icon_is_argb_in_network_order() {
        let icon = pixmap(include_bytes!("../../assets/app-icon/icons/48x48.png"));
        assert_eq!((icon.width, icon.height, icon.data.len()), (48, 48, 48 * 48 * 4));
        let png = image::load_from_memory(include_bytes!("../../assets/app-icon/icons/48x48.png")).unwrap();
        let [r, g, b, a] = png.into_rgba8().get_pixel(24, 24).0;
        let middle = (24 * 48 + 24) * 4;
        assert_eq!(icon.data[middle..middle + 4], [a, r, g, b]);
    }
    #[test]
    fn a_click_opens_and_the_menu_opens_or_quits() {
        use ksni::Tray as _;
        let (asks, asked) = async_channel::unbounded();
        let mut icon = Icon { asks, shown: Arc::new(AtomicBool::new(false)) };
        icon.activate(0, 0, None);
        assert!(matches!(asked.try_recv(), Ok(Ask::Open)));
        let mut items = icon.menu();
        for quits in [true, false] {
            let Some(ksni::MenuItem::Standard(item)) = (if quits { items.pop() } else { items.drain(..).next() })
            else {
                panic!("an entry")
            };
            (item.activate)(&mut icon, None);
            assert_eq!(matches!(asked.try_recv(), Ok(Ask::Quit)), quits);
        }
        icon.tray_available();
        assert!(icon.shown.load(Relaxed));
        assert!(icon.tray_unavailable(ksni::Error::NoHost), "it waits for the tray to come back");
        assert!(!icon.shown.load(Relaxed));
    }
}
