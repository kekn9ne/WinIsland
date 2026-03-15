use chrono::{Datelike, Local, Timelike};
use raw_window_handle::HasWindowHandle;

mod media;
mod notifications;

slint::include_modules!();

#[derive(serde::Serialize, serde::Deserialize)]
struct AppState {
    active_page: i32,
}

impl AppState {
    fn path() -> std::path::PathBuf {
        let mut path = std::env::current_exe().unwrap_or_default();
        path.set_file_name("dynamic_island_state.json");
        path
    }

    fn load() -> Self {
        if let Ok(file) = std::fs::File::open(Self::path()) {
            if let Ok(state) = serde_json::from_reader(file) {
                return state;
            }
        }
        Self { active_page: 0 }
    }

    fn save(&self) {
        if let Ok(file) = std::fs::File::create(Self::path()) {
            let _ = serde_json::to_writer(file, self);
        }
    }
}



fn apply_taskbar_style(hwnd: windows::Win32::Foundation::HWND) {
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::*;
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mut new_style = ex_style & !(WS_EX_APPWINDOW.0 as isize);
        new_style |= WS_EX_TOOLWINDOW.0 as isize;

        if new_style != ex_style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);
            
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    // Enable Per-Monitor DPI Awareness v2 — essential for crisp text on scaled displays
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }

    // Initialize winit backend with FemtoVG renderer
    slint::platform::set_platform(Box::new(
        i_slint_backend_winit::Backend::new().unwrap()
    ));

    // Initialize Tokio Runtime
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();

    let ui = AppWindow::new()?;

    ui.set_window_opacity(1.0);
    let ui_weak = ui.as_weak();

    // 100ms delayed hide/show to ensure taskbar exclusion sticks
    let ui_handle_taskbar = ui.as_weak();
    let taskbar_timer = slint::Timer::default();
    taskbar_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_millis(100),
        move || {
            if let Some(ui) = ui_handle_taskbar.upgrade() {
                use i_slint_backend_winit::WinitWindowAccessor;
                use raw_window_handle::HasWindowHandle;

                ui.window().with_winit_window(
                    |winit_win: &i_slint_backend_winit::winit::window::Window| {
                        winit_win.set_visible(false);

                        if let Ok(handle) = winit_win.window_handle() {
                            if let raw_window_handle::RawWindowHandle::Win32(h) = handle.as_raw() {
                                let hwnd = windows::Win32::Foundation::HWND(h.hwnd.get() as *mut _);
                                apply_taskbar_style(hwnd);
                            }
                        }

                        winit_win.set_visible(true);
                    },
                );
            }
        },
    );
    let _taskbar_timer = taskbar_timer;

    // Initialize Media Controller (Async)
    let media_controller = rt.block_on(async {
         media::MediaController::new(ui_weak.clone()).await
    });

    // Initialize Notification Controller (Async)
    let notif_controller = rt.block_on(async {
        notifications::NotificationController::new(ui_weak.clone()).await
    });
    if let Err(ref e) = notif_controller {
        eprintln!("Notification controller failed: {}", e);
    }
    let _notif_controller = notif_controller.ok();
    
    // Interpolation Timer (Keep alive)
    let mut _interp_timer = None;

    if let Ok(controller) = &media_controller {
        let state = controller.get_state();
        let ui_handle = ui.as_weak();
        let timer = slint::Timer::default();
        let anim_start = std::time::Instant::now();
        timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(16), move || {
             let now = std::time::Instant::now();
             let t = now.duration_since(anim_start).as_secs_f64(); // Time since app start
             
             if let Ok(state) = state.lock() {
                // Progress bar simulation
                let elapsed = now.duration_since(state.last_updated_time).as_secs_f64();
                let current_secs = state.anchor_position.as_secs_f64() + (elapsed * state.playback_rate);
                let total_secs = state.duration.as_secs_f64();
                
                let progress = if total_secs > 0.0 {
                    (current_secs / total_secs).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };

                // Visualizer bars (sine-wave simulation, 6 bars, bell-curve)
                let is_playing = state.is_playing;
                
                if let Some(ui) = ui_handle.upgrade() {
                    ui.set_media_progress(progress);

                    // Format current / total time as m:ss
                    let cur_clamped = current_secs.clamp(0.0, total_secs);
                    let cur_min = (cur_clamped / 60.0) as u32;
                    let cur_sec = (cur_clamped % 60.0) as u32;
                    let tot_min = (total_secs / 60.0) as u32;
                    let tot_sec = (total_secs % 60.0) as u32;
                    ui.set_media_current_time(format!("{}:{:02}", cur_min, cur_sec).into());
                    ui.set_media_total_time(format!("{}:{:02}", tot_min, tot_sec).into());
                    
                    if is_playing {
                        // Each bar: base wave * modulation wave
                        // Bell curve: outer(1,6)=60%, mid(2,5)=85%, center(3,4)=100%
                        let wave = |freq1: f64, freq2: f64| -> f64 {
                            ((t * freq1).sin() * 0.5 + 0.5)
                            * ((t * freq2).sin() * 0.3 + 0.7)
                        };
                        
                        ui.set_vis_bar_1((wave(3.7, 1.3) * 0.60) as f32);  // outer
                        ui.set_vis_bar_2((wave(5.3, 2.1) * 0.85) as f32);  // mid
                        ui.set_vis_bar_3((wave(4.7, 1.9) * 1.00) as f32);  // center
                        ui.set_vis_bar_4((wave(6.1, 2.3) * 1.00) as f32);  // center
                        ui.set_vis_bar_5((wave(4.1, 1.7) * 0.85) as f32);  // mid
                        ui.set_vis_bar_6((wave(3.3, 1.1) * 0.60) as f32);  // outer
                    } else {
                        // Smoothly decay to zero when paused
                        let decay = |current: f32| -> f32 { (current * 0.9).max(0.0) };
                        ui.set_vis_bar_1(decay(ui.get_vis_bar_1()));
                        ui.set_vis_bar_2(decay(ui.get_vis_bar_2()));
                        ui.set_vis_bar_3(decay(ui.get_vis_bar_3()));
                        ui.set_vis_bar_4(decay(ui.get_vis_bar_4()));
                        ui.set_vis_bar_5(decay(ui.get_vis_bar_5()));
                        ui.set_vis_bar_6(decay(ui.get_vis_bar_6()));
                    }
                }
             }
        });
        _interp_timer = Some(timer);
    }

    // Bind Media Controls
    if let Ok(controller) = &media_controller {
        let c_prev = controller.clone();
        let h_prev = rt.handle().clone();
        ui.on_media_prev(move || {
            let c = c_prev.clone();
            h_prev.spawn(async move { c.prev().await; });
        });
        
        let c_play = controller.clone();
        let h_play = rt.handle().clone();
        ui.on_media_toggle_play(move || {
            let c = c_play.clone();
            h_play.spawn(async move { c.toggle_play().await; });
        });
        
        let c_next = controller.clone();
        let h_next = rt.handle().clone();
        ui.on_media_next(move || {
            let c = c_next.clone();
            h_next.spawn(async move { c.next().await; });
        });
        
        let c_sync = controller.clone();
        ui.on_request_media_sync(move || {
            c_sync.force_sync();
        });
    }

    // Keep controller alive
    let _media_controller = media_controller.clone(); // Clone if needed or just move

    // Load State
    let app_state = AppState::load();
    ui.set_active_page(app_state.active_page);
    let mut last_saved_page = app_state.active_page;

    // ... (Re-centering Logic remains same)
    // Re-centering Logic
    let center_window = move |ui: &AppWindow| {
        let window = ui.window();
        if let Ok(displays) = display_info::DisplayInfo::all() {
            if let Some(display) = displays.iter().find(|d| d.is_primary) {
                let window_size = window.size();
                if window_size.width > 0 {
                    let x = (display.width as i32 - window_size.width as i32) / 2;
                    window.set_position(slint::PhysicalPosition::new(x, 8));
                }
            }
        }
    };

    // ... (Timers remain same)
    // Initial centering loop + Show Desktop protection
    let ui_handle = ui.as_weak();
    let timer_center = slint::Timer::default();
    timer_center.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(16),
        move || {
            if let Some(ui) = ui_handle.upgrade() {
                center_window(&ui);
                
                // Show Desktop protection: detect minimize and restore
                let wh = ui.window().window_handle();
                if let Ok(handle) = wh.window_handle() {
                    if let raw_window_handle::RawWindowHandle::Win32(h) = handle.as_raw() {
                        let hwnd = windows::Win32::Foundation::HWND(h.hwnd.get() as *mut _);
                        apply_taskbar_style(hwnd);
                        unsafe {
                            if windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool() {
                                // Restore from minimize (Show Desktop)
                                let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                                    hwnd,
                                    windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
                                );
                                // Re-apply topmost
                                let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                                    hwnd,
                                    Some(windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST),
                                    0, 0, 0, 0,
                                    windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
                                );
                            }
                        }
                    }
                }
            }
        },
    );


    center_window(&ui);

    let ui_handle = ui.as_weak();
    ui.on_request_recenter(move || {
        if let Some(ui) = ui_handle.upgrade() {
            center_window(&ui);
            let ui_weak_anim = ui_handle.clone();
            let anim_timer = std::rc::Rc::new(slint::Timer::default());
            let anim_timer_clone = anim_timer.clone();
            let start_time = std::time::Instant::now();
            anim_timer.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(16),
                move || {
                    if let Some(ui) = ui_weak_anim.upgrade() {
                        center_window(&ui);
                        if start_time.elapsed().as_millis() > 400 {
                            anim_timer_clone.stop();
                        }
                    } else {
                        anim_timer_clone.stop();
                    }
                },
            );
        }
    });

    // Clock & State Persistence Timer
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(1000),
        move || {
            if let Some(ui) = ui_weak.upgrade() {
                let now = Local::now();
                let time_str = format!("{:02}:{:02}", now.hour(), now.minute());
                ui.set_time_string(time_str.into());

                let date_str = now.format("%A, %d %B").to_string();
                ui.set_date_string(date_str.into());

                ui.set_current_day(now.day() as i32);

                // Persistence Check
                let current_page = ui.get_active_page();
                if current_page != last_saved_page {
                    last_saved_page = current_page;
                    let state = AppState {
                        active_page: current_page,
                    };
                    state.save();
                }
            }
        },
    );

    // Calendar Calibration
    {
        let ui = ui.as_weak().unwrap();
        let now = Local::now();
        let first_day = now.date_naive().with_day(1).unwrap();
        let days_in_month = if now.month() == 12 {
            31
        } else {
            let next_month = now
                .date_naive()
                .with_month(now.month() + 1)
                .unwrap()
                .with_day(1)
                .unwrap();
            next_month.signed_duration_since(first_day).num_days()
        };
        let start_weekday = first_day.weekday().num_days_from_monday();
        let mut days: Vec<i32> = Vec::new();
        for _ in 0..start_weekday {
            days.push(0);
        }
        for d in 1..=days_in_month {
            days.push(d as i32);
        }
        while days.len() < 42 {
            days.push(0);
        }
        let model = std::rc::Rc::new(slint::VecModel::from(days));
        ui.set_calendar_days(model.into());
    }

    // Pre-show initialization: set time immediately so clock is never empty
    {
        let now = Local::now();
        let time_str = format!("{:02}:{:02}", now.hour(), now.minute());
        ui.set_time_string(time_str.into());
        let date_str = now.format("%A, %d %B").to_string();
        ui.set_date_string(date_str.into());
        ui.set_current_day(now.day() as i32);
    }



    ui.run()
}

trait MonthName {
    fn month_name(&self) -> &'static str;
}

impl MonthName for chrono::DateTime<chrono::Local> {
    fn month_name(&self) -> &'static str {
        match self.month() {
            1 => "January",
            2 => "February",
            3 => "March",
            4 => "April",
            5 => "May",
            6 => "June",
            7 => "July",
            8 => "August",
            9 => "September",
            10 => "October",
            11 => "November",
            12 => "December",
            _ => "",
        }
    }
}
