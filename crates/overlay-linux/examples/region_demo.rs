#[cfg(target_os = "linux")]
fn main() {
    use std::sync::Arc;

    use snapline_core::geometry::{DpiScale, Px, Rect};
    use snapline_core::image::Image;
    use snapline_core::ports::{
        FrozenDesktop, FrozenMonitor, MagnifierSettings, Monitor, OverlayHost, OverlayRequest,
        OverlayTheme,
    };
    use snapline_overlay_linux::LinuxOverlay;

    let path = std::env::args().nth(1).unwrap_or_default();
    let decoded = image::open(&path).map(image::DynamicImage::into_rgba8);
    let Ok(decoded) = decoded else {
        eprintln!("usage: region_demo <screenshot.png>");
        return;
    };
    let (width, height) = (decoded.width(), decoded.height());
    let bgra: Vec<u8> = decoded
        .pixels()
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], 255])
        .collect();
    let Ok(frame) = Image::new(width, height, width as usize * 4, bgra) else {
        return;
    };
    let bounds = Rect::new(Px(0), Px(0), Px(width as i32), Px(height as i32));
    let desktop = FrozenDesktop {
        monitors: vec![FrozenMonitor {
            monitor: Monitor {
                id: 0,
                name: "Demo".to_owned(),
                bounds,
                work_area: bounds,
                dpi: DpiScale::ONE,
                primary: true,
            },
            image: Arc::new(frame),
        }],
    };
    let request = OverlayRequest {
        desktop,
        annotate: false,
        upload_on_finish: false,
        snap: snapline_core::overlay::SnapSet::default(),
        magnifier: MagnifierSettings::default(),
        full_screen_crosshair: false,
        theme: OverlayTheme::Dark,
    };
    let worker = std::thread::spawn(move || {
        let overlay = LinuxOverlay::new(Arc::new(|| true));
        let result = overlay.select_region(request);
        println!("result: {result:?}");
        let _ = slint::quit_event_loop();
    });
    if let Err(error) = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()
    {
        eprintln!("{error}");
        return;
    }
    let _ = slint::run_event_loop_until_quit();
    let _ = worker.join();
}

#[cfg(not(target_os = "linux"))]
fn main() {}
