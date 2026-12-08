use std::{net::SocketAddr, path::PathBuf};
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
    Menu(tray_icon::menu::MenuId),
}

fn resolve_ui_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("OXIDE_UI_DIR") {
        return PathBuf::from(custom);
    }
    let cwd_ui = PathBuf::from("ui");
    if cwd_ui.join("index.html").is_file() {
        return cwd_ui;
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1) {
            let candidate = ancestor.join("ui");
            if candidate.join("index.html").is_file() {
                return candidate;
            }
        }
    }
    cwd_ui
}

/// A 32×32 ring in OXIDE's lime, drawn in code so there is no icon file to ship.
fn tray_icon_image() -> anyhow::Result<tray_icon::Icon> {
    const N: u32 = 32;
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
            let d = (dx * dx + dy * dy).sqrt();
            let ring = (9.0..=14.5).contains(&d);
            let dot = d <= 4.0;
            if ring || dot {
                rgba.extend_from_slice(&[0xc6, 0xff, 0x00, 0xff]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Ok(tray_icon::Icon::from_rgba(rgba, N, N)?)
}

fn show_toast(title: &str, body: &str) {
    let mut n = notify_rust::Notification::new();
    n.summary(title).body(body).appname("OXIDE");
    if let Err(e) = n.show() {
        tracing::warn!("notification failed: {e}");
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "oxide_desktop=info,oxide_daemon=info,oxide_core=info".into()),
        )
        .init();

    let ui_dir = resolve_ui_dir();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let bound_addr = rt.block_on(async move {
        let primary = SocketAddr::from(([127, 0, 0, 1], 4096));
        match oxide_daemon::spawn_daemon(primary, ui_dir.clone()).await {
            Ok((addr, _handle)) => Ok(addr),
            Err(_) => {
                let fallback = SocketAddr::from(([127, 0, 0, 1], 0));
                let (addr, _handle) = oxide_daemon::spawn_daemon(fallback, ui_dir).await?;
                Ok::<SocketAddr, anyhow::Error>(addr)
            }
        }
    })?;

    let url = format!("http://{bound_addr}");
    tracing::info!("Launching frameless native OXIDE desktop app -> {url}");

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("OXIDE // Rust Multi-Agent Control Center")
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(1380.0, 860.0))
        .with_min_inner_size(LogicalSize::new(960.0, 620.0))
        .build(&event_loop)?;

    // Tray: left click shows/hides; the menu can halt PC control or quit for real.
    let show_item = MenuItem::new("Show / hide OXIDE", true, None);
    let halt_item = MenuItem::new("■ Halt PC control", true, None);
    let quit_item = MenuItem::new("Quit OXIDE (stops running agents)", true, None);
    let menu = Menu::new();
    menu.append_items(&[&show_item, &halt_item, &PredefinedMenuItem::separator(), &quit_item])?;
    let _tray = TrayIconBuilder::new()
        .with_tooltip("OXIDE")
        .with_icon(tray_icon_image()?)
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
        .with_ipc_handler(move |req| {
            let msg = req.body().as_str();
            let ev = match msg {
                "win:drag" => Some(UserEvent::DragWindow),
                "win:min" => Some(UserEvent::Minimize),
                "win:max" => Some(UserEvent::ToggleMaximize),
                "win:close" => Some(UserEvent::Close),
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

    let mut told_about_tray = false;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } | Event::UserEvent(UserEvent::Close) => {
                window.set_visible(false);
                if !told_about_tray {
                    told_about_tray = true;
                    show_toast("OXIDE is still running", "Agents keep working in the background. Click the tray icon to come back; Quit is in its menu.");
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
            Event::UserEvent(UserEvent::TrayToggle) => {
                if window.is_visible() && !window.is_minimized() {
                    window.set_visible(false);
                } else {
                    window.set_visible(true);
                    window.set_minimized(false);
                    window.set_focus();
                }
            }
            Event::UserEvent(UserEvent::Menu(id)) => {
                if id == *show_item.id() {
                    let visible = window.is_visible() && !window.is_minimized();
                    window.set_visible(!visible);
                    if !visible {
                        window.set_minimized(false);
                        window.set_focus();
                    }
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
