use slint::{Weak, SharedPixelBuffer, Rgba8Pixel};
use std::sync::{Arc, Mutex};
use windows::UI::Notifications::Management::UserNotificationListener;
use windows::Storage::Streams::DataReader;

use crate::AppWindow;

/// A single notification entry
#[derive(Clone, Debug)]
pub struct NotificationEntry {
    pub id: u32,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub time: String, // "HH:MM" format
    pub icon: Option<SharedPixelBuffer<Rgba8Pixel>>,
}

/// Max notifications to keep in the list
const MAX_NOTIFICATIONS: usize = 20;

/// Polling interval in milliseconds
const POLL_INTERVAL_MS: u64 = 3000;

/// Shared notification state
#[derive(Clone)]
pub struct NotificationController {
    listener: Arc<UserNotificationListener>,
    ui_handle: Weak<AppWindow>,
    entries: Arc<Mutex<Vec<NotificationEntry>>>,
    /// Track notification IDs to detect changes without full re-render
    known_ids: Arc<Mutex<Vec<u32>>>,
    _poll_timer: Arc<slint::Timer>,
}

impl NotificationController {
    pub async fn new(ui_handle: Weak<AppWindow>) -> Result<Self, Box<dyn std::error::Error>> {
        let listener = UserNotificationListener::Current()?;

        // Request access
        let access = listener.RequestAccessAsync()?.await?;
        if access != windows::UI::Notifications::Management::UserNotificationListenerAccessStatus::Allowed {
            return Err("Notification access denied. Please enable in Windows Settings → Privacy → Notifications.".into());
        }

        let listener = Arc::new(listener);
        let entries = Arc::new(Mutex::new(Vec::new()));
        let known_ids = Arc::new(Mutex::new(Vec::new()));

        // Initial load
        let initial_entries = Self::fetch_all(&listener).await;
        {
            let ids: Vec<u32> = initial_entries.iter().map(|e| e.id).collect();
            *known_ids.lock().unwrap() = ids;
            *entries.lock().unwrap() = initial_entries.clone();
        }
        push_entries_to_ui(initial_entries, ui_handle.clone());

        // Set up polling timer
        let poll_timer = slint::Timer::default();
        let listener_for_poll = listener.clone();
        let entries_for_poll = entries.clone();
        let known_ids_for_poll = known_ids.clone();
        let ui_for_poll = ui_handle.clone();

        poll_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(POLL_INTERVAL_MS),
            move || {
                let listener_c = listener_for_poll.clone();
                let entries_c = entries_for_poll.clone();
                let known_ids_c = known_ids_for_poll.clone();
                let ui_c = ui_for_poll.clone();

                std::thread::spawn(move || {
                    if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        rt.block_on(async {
                            // Quick check: get current notification IDs
                            let current_ids = Self::fetch_ids(&listener_c).await;

                            // Compare with known IDs
                            let ids_changed = {
                                let known = known_ids_c.lock().unwrap();
                                *known != current_ids
                            };

                            if ids_changed {
                                // Full refresh needed
                                let new_entries = Self::fetch_all(&listener_c).await;
                                {
                                    *known_ids_c.lock().unwrap() = new_entries.iter().map(|e| e.id).collect();
                                    *entries_c.lock().unwrap() = new_entries.clone();
                                }
                                push_entries_to_ui(new_entries, ui_c);
                            }
                        });
                    }
                });
            },
        );

        let controller = Self {
            listener,
            ui_handle,
            entries,
            known_ids,
            _poll_timer: Arc::new(poll_timer),
        };

        Ok(controller)
    }

    /// Fetch just the IDs of current notifications (lightweight check)
    async fn fetch_ids(listener: &UserNotificationListener) -> Vec<u32> {
        let notifications = match listener.GetNotificationsAsync(
            windows::UI::Notifications::NotificationKinds::Toast,
        ) {
            Ok(op) => match op.await {
                Ok(list) => list,
                Err(_) => return Vec::new(),
            },
            Err(_) => return Vec::new(),
        };

        let mut ids = Vec::new();
        if let Ok(size) = notifications.Size() {
            for i in 0..size {
                if let Ok(notif) = notifications.GetAt(i) {
                    ids.push(notif.Id().unwrap_or(0));
                }
            }
        }
        ids.reverse();
        ids.truncate(MAX_NOTIFICATIONS);
        ids
    }

    /// Fetches all current notifications from Windows
    async fn fetch_all(listener: &UserNotificationListener) -> Vec<NotificationEntry> {
        let notifications = match listener.GetNotificationsAsync(
            windows::UI::Notifications::NotificationKinds::Toast,
        ) {
            Ok(op) => match op.await {
                Ok(list) => list,
                Err(_) => return Vec::new(),
            },
            Err(_) => return Vec::new(),
        };

        let mut new_entries = Vec::new();
        let now = chrono::Local::now();

        if let Ok(size) = notifications.Size() {
            for i in 0..size {
                if let Ok(notif) = notifications.GetAt(i) {
                    if let Some(mut entry) = Self::parse_notification(&notif, &now) {
                        entry.icon = Self::fetch_app_icon(&notif).await;
                        new_entries.push(entry);
                    }
                }
            }
        }

        // Reverse so newest is first
        new_entries.reverse();
        new_entries.truncate(MAX_NOTIFICATIONS);
        new_entries
    }

    /// Parse a UserNotification into our struct
    fn parse_notification(
        notif: &windows::UI::Notifications::UserNotification,
        _now: &chrono::DateTime<chrono::Local>,
    ) -> Option<NotificationEntry> {
        let id = notif.Id().unwrap_or(0);
        let toast = notif.Notification().ok()?;

        // Get app display name
        let app_info = notif.AppInfo().ok();
        let app_name = app_info
            .and_then(|ai| ai.DisplayInfo().ok())
            .and_then(|di| di.DisplayName().ok())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "Unknown".into());

        // Get creation time
        let creation = notif.CreationTime().ok();
        let time_str = if let Some(dt) = creation {
            // Windows DateTime to unix timestamp
            // Windows FILETIME epoch: Jan 1, 1601. Unix epoch: Jan 1, 1970.
            // Difference: 11644473600 seconds
            let ticks = dt.UniversalTime;
            let secs_since_1601 = ticks / 10_000_000;
            let unix_secs = secs_since_1601 - 11_644_473_600;
            let naive = chrono::DateTime::from_timestamp(unix_secs, 0);
            if let Some(utc) = naive {
                let local: chrono::DateTime<chrono::Local> = utc.into();
                local.format("%H:%M").to_string()
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        // Parse toast XML for title + body
        let (title, body) = Self::extract_toast_text(&toast);

        Some(NotificationEntry {
            id,
            app_name,
            title,
            body,
            time: time_str,
            icon: None,
        })
    }

    /// Fetch the app icon/logo for a notification
    async fn fetch_app_icon(
        notif: &windows::UI::Notifications::UserNotification,
    ) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
        let app_info = notif.AppInfo().ok()?;
        let display_info = app_info.DisplayInfo().ok()?;
        let size = windows::Foundation::Size { Width: 32.0, Height: 32.0 };
        let logo_ref = display_info.GetLogo(size).ok()?;
        let stream = logo_ref.OpenReadAsync().ok()?.await.ok()?;
        let stream_size = stream.Size().ok()? as u32;
        if stream_size == 0 { return None; }
        let reader = DataReader::CreateDataReader(&stream).ok()?;
        reader.LoadAsync(stream_size).ok()?.await.ok()?;
        let mut buffer = vec![0u8; stream_size as usize];
        reader.ReadBytes(&mut buffer).ok()?;
        let img = image::load_from_memory(&buffer).ok()?;
        let rgba = img.into_rgba8();
        let width = rgba.width();
        let height = rgba.height();
        Some(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba.as_raw(), width, height))
    }

    /// Extract title and body from toast notification XML
    fn extract_toast_text(toast: &windows::UI::Notifications::Notification) -> (String, String) {
        let mut title = String::new();
        let mut body = String::new();

        if let Ok(visual) = toast.Visual() {
            if let Ok(bindings) = visual.Bindings() {
                if let Ok(size) = bindings.Size() {
                    if size > 0 {
                        if let Ok(binding) = bindings.GetAt(0) {
                            if let Ok(texts) = binding.GetTextElements() {
                                if let Ok(text_count) = texts.Size() {
                                    if text_count > 0 {
                                        if let Ok(t) = texts.GetAt(0) {
                                            title = t.Text().unwrap_or_default().to_string();
                                        }
                                    }
                                    if text_count > 1 {
                                        if let Ok(t) = texts.GetAt(1) {
                                            body = t.Text().unwrap_or_default().to_string();
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        (title, body)
    }
}

/// Shared helper: push notification entries to Slint UI
fn push_entries_to_ui(entries: Vec<NotificationEntry>, ui_handle: Weak<AppWindow>) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = ui_handle.upgrade() {
            let count = entries.len().min(MAX_NOTIFICATIONS);

            let mut app_names = Vec::new();
            let mut titles = Vec::new();
            let mut bodies = Vec::new();
            let mut times = Vec::new();
            let mut icons = Vec::new();
            let mut initials = Vec::new();

            for entry in entries.iter().take(count) {
                app_names.push(slint::SharedString::from(entry.app_name.as_str()));
                titles.push(slint::SharedString::from(entry.title.as_str()));
                bodies.push(slint::SharedString::from(entry.body.as_str()));
                times.push(slint::SharedString::from(entry.time.as_str()));
                let initial = entry.app_name.chars().next().unwrap_or('?').to_uppercase().to_string();
                initials.push(slint::SharedString::from(initial.as_str()));
                if let Some(ref buf) = entry.icon {
                    icons.push(slint::Image::from_rgba8(buf.clone()));
                } else {
                    icons.push(slint::Image::default());
                }
            }

            let app_model = std::rc::Rc::new(slint::VecModel::from(app_names));
            let title_model = std::rc::Rc::new(slint::VecModel::from(titles));
            let body_model = std::rc::Rc::new(slint::VecModel::from(bodies));
            let time_model = std::rc::Rc::new(slint::VecModel::from(times));
            let icon_model = std::rc::Rc::new(slint::VecModel::from(icons));
            let initial_model = std::rc::Rc::new(slint::VecModel::from(initials));

            ui.set_notif_count(count as i32);
            ui.set_notif_app_names(app_model.into());
            ui.set_notif_titles(title_model.into());
            ui.set_notif_bodies(body_model.into());
            ui.set_notif_times(time_model.into());
            ui.set_notif_icons(icon_model.into());
            ui.set_notif_app_initials(initial_model.into());
        }
    });
}
