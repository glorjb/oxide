use std::{net::SocketAddr, path::PathBuf};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::WebViewBuilder;

#[derive(Debug, Clone, Copy)]
enum UserEvent {
    DragWindow,
    Minimize,
    ToggleMaximize,
    Close,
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

    let _webview = WebViewBuilder::new()
        .with_url(&url)
        .with_ipc_handler(move |req| {
            let msg = req.body().as_str();
            let ev = match msg {
                "win:drag" => Some(UserEvent::DragWindow),
                "win:min" => Some(UserEvent::Minimize),
                "win:max" => Some(UserEvent::ToggleMaximize),
                "win:close" => Some(UserEvent::Close),
                _ => None,
            };
            if let Some(e) = ev {
                let _ = proxy.send_event(e);
            }
        })
        .build(&window)?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(UserEvent::DragWindow) => {
                let _ = window.drag_window();
            }
            Event::UserEvent(UserEvent::Minimize) => {
                window.set_minimized(true);
            }
            Event::UserEvent(UserEvent::ToggleMaximize) => {
                window.set_maximized(!window.is_maximized());
            }
            Event::UserEvent(UserEvent::Close) => {
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}
