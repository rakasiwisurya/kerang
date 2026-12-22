//! Native macOS window: transparent titlebar, content view under the titlebar,
//! and an NSVisualEffectView backing material (`UnderWindowBackground`).
//!
//! The webview draws on top with a transparent background (see `main.rs`); the
//! glass look comes from here, not from CSS.

use tao::{
    dpi::LogicalSize,
    event_loop::EventLoop,
    window::{Window, WindowBuilder},
};
#[cfg(target_os = "macos")]
use tao::platform::macos::{WindowBuilderExtMacOS, WindowExtMacOS};
#[cfg(target_os = "macos")]
use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial, NSVisualEffectState};

/// Default window size: the window in the mockup is 1512×982; we open a bit
/// smaller and let the user resize (min 960×640).
pub const DEFAULT_SIZE: (f64, f64) = (1280.0, 860.0);
pub const MIN_SIZE: (f64, f64) = (960.0, 640.0);

/// Elsewhere (Windows): a plain window with the native titlebar; the page
/// paints its own opaque background (`html.win` in `app.css`).
#[cfg(not(target_os = "macos"))]
pub fn create<T>(event_loop: &EventLoop<T>) -> Window {
    let builder = WindowBuilder::new()
        .with_title("Kerang")
        .with_inner_size(LogicalSize::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1))
        .with_min_inner_size(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1));
    // Resource 1 is the icon `build.rs` embeds.
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
        let icon = tao::window::Icon::from_resource(1, None).ok();
        builder.with_window_icon(icon.clone()).with_taskbar_icon(icon)
    };
    builder.build(event_loop).expect("build window")
}

#[cfg(target_os = "macos")]
pub fn create<T>(event_loop: &EventLoop<T>) -> Window {
    let window = WindowBuilder::new()
        .with_title("Kerang")
        .with_inner_size(LogicalSize::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1))
        .with_min_inner_size(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1))
        .with_titlebar_transparent(true)
        .with_fullsize_content_view(true)
        .with_title_hidden(true)
        .with_has_shadow(true)
        .with_transparent(true)
        .build(event_loop)
        .expect("build window");

    if let Err(err) = apply_vibrancy(
        &window,
        NSVisualEffectMaterial::UnderWindowBackground,
        Some(NSVisualEffectState::Active),
        Some(14.0),
    ) {
        tracing::warn!("vibrancy unavailable: {err}");
    }

    window
}

/// Logical pixels to push the three window buttons down, relative to where
/// AppKit puts them. The web titlebar is 44 px tall; the buttons land at
/// y≈8..20 and look like they float in the top corner. tao's
/// `with_traffic_light_inset` only takes effect inside `drawRect:`, which a
/// transparent webview window never paints — so nudge the NSButton frames
/// directly once the window exists.
#[cfg(target_os = "macos")]
const TRAFFIC_LIGHT_DROP: f64 = 10.0;

#[cfg(target_os = "macos")]
pub fn nudge_traffic_lights(window: &tao::window::Window) {
    use objc2_app_kit::{NSWindow, NSWindowButton};

    let ptr = window.ns_window() as *mut NSWindow;
    if ptr.is_null() {
        return;
    }
    // SAFETY: `window` owns the NSWindow; we only read button frames and
    // shift them inside their existing superview.
    unsafe {
        let ns_window: &NSWindow = &*ptr;
        for which in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            let Some(button) = ns_window.standardWindowButton(which) else {
                continue;
            };
            let mut origin = button.frame().origin;
            origin.y -= TRAFFIC_LIGHT_DROP;
            button.setFrameOrigin(origin);
        }
    }
}
