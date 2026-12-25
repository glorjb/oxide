//! The Oxide desktop app: a window and a tray icon around the engine in `oxide-daemon`.

// No console window behind the app. Debug builds keep it for their log.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icon;

use oxide_daemon::instance;
use std::{net::SocketAddr, path::Path};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};
use wry::WebViewBuilder;

#[derive(Debug, Clone)]
enum UserEvent {
    DragWindow,
    Minimize,
    ToggleMaximize,
    /// The window's × button: hide to the tray, agents keep running.
    Close,
    Notify { title: String, body: String },
    /// Page zoom from Settings → GENERAL → UI SIZE.
    Zoom(f64),
    TrayToggle,
    /// The app was started again: come to the front.
    Show,
    Menu(tray_icon::menu::MenuId),
}

fn show_toast(title: &str, body: &str) {
    let mut n = notify_rust::Notification::new();
    n.summary(title).body(body).appname("Oxide");
    if let Err(e) = n.show() {
        tracing::warn!("notification failed: {e}");
    }
}

fn show(window: &tao::window::Window) {
    window.set_visible(true);
    window.set_minimized(false);
    window.set_focus();
}

fn toggle(window: &tao::window::Window) {
    if window.is_visible() && !window.is_minimized() {
        window.set_visible(false);
    } else {
        show(window);
    }
}

/// Release builds have no console, so their log goes to `oxide.log` in the data folder.
fn start_log(home: &Path) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "oxide=info,oxide_daemon=info,oxide_core=info".into());
    let log = tracing_subscriber::fmt().with_env_filter(filter);
    match std::fs::File::create(home.join("oxide.log")) {
        Ok(file) if !cfg!(debug_assertions) => log.with_ansi(false).with_writer(std::sync::Mutex::new(file)).init(),
        _ => log.init(),
    }
}

/// Starts the engine and returns its address, or `None` when an Oxide that is already
/// running came to the front instead.
async fn engine_url(home: &Path) -> anyhow::Result<Option<String>> {
    if let Some(running) = instance::find_running(home).await {
        if running.has_window && running.show().await {
            return Ok(None);
        }
        // A headless daemon owns this data: open a window on it.
        return Ok(Some(running.url));
    }
    let port = std::env::var("OXIDE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(4096);
    let ui_dir = oxide_daemon::ui::dir_from_env();
    let local = |port| SocketAddr::from(([127, 0, 0, 1], port));
    let addr = match oxide_daemon::spawn_daemon(local(port), ui_dir.clone()).await {
        Ok((addr, _)) => addr,
        Err(e) => {
            // Another program has the port. Nothing depends on the number, so take a free one.
            tracing::warn!("port {port}: {e}");
            oxide_daemon::spawn_daemon(local(0), ui_dir).await?.0
        }
    };
    Ok(Some(format!("http://{addr}")))
}

fn main() {
    let home = oxide_daemon::home_dir();
    let _ = std::fs::create_dir_all(&home);
    start_log(&home);
    if let Err(e) = run(&home) {
        tracing::error!("{e:#}");
        // Without a console this is the only place the user can see what went wrong.
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Oxide could not start")
            .set_description(format!("{e:#}\n\nOxide needs Microsoft Edge WebView2, which is part of Windows 11. The log is in {}.", home.join("oxide.log").display()))
            .show();
        std::process::exit(1);
    }
}

fn run(home: &Path) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let Some(url) = rt.block_on(engine_url(home))? else {
        return Ok(());
    };
    tracing::info!("opening the window on {url}");

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("Oxide")
        .with_window_icon(tao::window::Icon::from_rgba(icon::ring(64), 64, 64).ok())
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(1380.0, 860.0))
        .with_min_inner_size(LogicalSize::new(640.0, 520.0))
        .build(&event_loop)?;

    // Tray: left click shows/hides; the menu can halt PC control or quit for real.
    let show_item = MenuItem::new("Show or hide Oxide", true, None);
    let halt_item = MenuItem::new("Stop PC control", true, None);
    let quit_item = MenuItem::new("Quit (stops running agents)", true, None);
    let menu = Menu::new();
    menu.append_items(&[&show_item, &halt_item, &PredefinedMenuItem::separator(), &quit_item])?;
    let _tray = TrayIconBuilder::new()
        .with_tooltip("Oxide")
        .with_icon(tray_icon::Icon::from_rgba(icon::ring(32), 32, 32)?)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;
    {
        let p = proxy.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                let _ = p.send_event(UserEvent::TrayToggle);
            }
        }));
        let p = proxy.clone();
        MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
            let _ = p.send_event(UserEvent::Menu(e.id));
        }));
    }

    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new()
        .with_url(&url)
        // The default theme's background, so opening the window does not flash white.
        .with_background_color((26, 31, 34, 255))
        .with_ipc_handler(move |req| {
            let msg = req.body().as_str();
            let ev = match msg {
                "win:drag" => Some(UserEvent::DragWindow),
                "win:min" => Some(UserEvent::Minimize),
                "win:max" => Some(UserEvent::ToggleMaximize),
                "win:close" => Some(UserEvent::Close),
                "win:show" => Some(UserEvent::Show),
                // `zoom:1.15` from Settings → UI SIZE.
                _ if msg.starts_with("zoom:") => msg["zoom:".len()..]
                    .parse::<f64>()
                    .ok()
                    .filter(|z| z.is_finite())
                    .map(|z| UserEvent::Zoom(z.clamp(0.8, 1.6))),
                // `notify:{"title":"…","body":"…"}` from the page when the window isn't in front.
                _ => msg.strip_prefix("notify:").and_then(|json| {
                    let v: serde_json::Value = serde_json::from_str(json).ok()?;
                    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").chars().take(200).collect::<String>();
                    Some(UserEvent::Notify { title: s("title"), body: s("body") })
                }),
            };
            if let Some(e) = ev {
                let _ = ipc_proxy.send_event(e);
            }
        })
        .build(&window)?;
    instance::claim_window();

    let mut told_about_tray = false;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } | Event::UserEvent(UserEvent::Close) => {
                window.set_visible(false);
                if !told_about_tray {
                    told_about_tray = true;
                    show_toast("Oxide is still running", "Agents keep working. Click the tray icon to come back. To close Oxide, right-click it and choose Quit.");
                }
            }
            Event::UserEvent(UserEvent::DragWindow) => {
                let _ = window.drag_window();
            }
            Event::UserEvent(UserEvent::Minimize) => {
                window.set_minimized(true);
            }
            Event::UserEvent(UserEvent::Zoom(z)) => {
                let _ = webview.zoom(z);
            }
            Event::UserEvent(UserEvent::ToggleMaximize) => {
                window.set_maximized(!window.is_maximized());
            }
            Event::UserEvent(UserEvent::Notify { title, body }) => {
                if !window.is_visible() || !window.is_focused() || window.is_minimized() {
                    show_toast(&title, &body);
                }
            }
            Event::UserEvent(UserEvent::TrayToggle) => toggle(&window),
            Event::UserEvent(UserEvent::Show) => show(&window),
            Event::UserEvent(UserEvent::Menu(id)) => {
                if id == *show_item.id() {
                    toggle(&window);
                } else if id == *halt_item.id() {
                    let _ = webview.evaluate_script("haltPcControl()");
                } else if id == *quit_item.id() {
                    *control_flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
}
