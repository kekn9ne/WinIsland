use slint::{Weak, Image, SharedPixelBuffer, Rgba8Pixel};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    },
    Foundation::TypedEventHandler,
    Storage::Streams::DataReader,
};
use image::GenericImageView;
use std::time::Duration;
use std::sync::{Arc, Mutex};

use crate::AppWindow;

#[derive(Clone, Copy)]
pub struct MediaState {
    pub anchor_position: Duration,
    pub duration: Duration,
    pub last_updated_time: std::time::Instant,
    pub playback_rate: f64,
    pub is_playing: bool,
}

#[derive(Clone)]
pub struct MediaController {
    manager: GlobalSystemMediaTransportControlsSessionManager,
    ui_handle: Weak<AppWindow>,
    state: Arc<Mutex<MediaState>>,
}

    // ... (imports remain)

    // ... (MediaState struct remains)

    // ... (MediaController struct remains)

impl MediaController {
    pub async fn new(ui_handle: Weak<AppWindow>) -> Result<Self, windows::core::Error> {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.await?;
        
        let state = Arc::new(Mutex::new(MediaState {
            anchor_position: Duration::ZERO,
            duration: Duration::from_secs(1), // Avoid div by zero
            last_updated_time: std::time::Instant::now(),
            playback_rate: 0.0,
            is_playing: false,
        }));

        // Initial setup
        let controller = Self {
            manager: manager.clone(),
            ui_handle: ui_handle.clone(),
            state: state.clone(),
        };

        controller.setup_listeners()?;
        controller.update_current_session();
        
        // NO POLLING LOOP. Pure Event Driven.

        Ok(controller)
    }

    pub fn get_state(&self) -> Arc<Mutex<MediaState>> {
        self.state.clone()
    }

    // HELPER: Syncs Anchor/Status/Rate from Windows to Shared State
    fn update_timeline_and_status(
        session: &GlobalSystemMediaTransportControlsSession,
        state: &Arc<Mutex<MediaState>>,
    ) {
        let now = std::time::Instant::now();
        let mut new_rate = 0.0;
        let mut new_playing = false;

        // 1. Status & Rate
        if let Ok(info) = session.GetPlaybackInfo() {
            if let Ok(status) = info.PlaybackStatus() {
                new_playing = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
            }
            if let Ok(rate) = info.PlaybackRate() {
                new_rate = rate.Value().unwrap_or(1.0);
            }
        }
        
        // CRITICAL FIX: If playing but rate is 0 (or missing), assume 1.0x speed.
        if new_playing && new_rate == 0.0 {
            new_rate = 1.0;
        }

        // 2. Timeline
        let mut new_pos = Duration::ZERO;
        let mut new_dur = Duration::from_secs(1); // avoid 0

        if let Ok(timeline) = session.GetTimelineProperties() {
            let start = timeline.StartTime().unwrap_or_default().Duration;
            let end = timeline.EndTime().unwrap_or_default().Duration;
            let position = timeline.Position().unwrap_or_default().Duration;

            if end > start && position >= 0 {
                let duration_ticks = (end - start) as u64;
                let position_ticks = position as u64;
                new_pos = std::time::Duration::from_nanos(position_ticks * 100);
                new_dur = std::time::Duration::from_nanos(duration_ticks * 100);
            }
        }

        // 3. Update State (Smart Seek Sync)
        if let Ok(mut s) = state.lock() {
            // Calculate current simulated position to detect Seeks/Jitter
            let elapsed = now.duration_since(s.last_updated_time).as_secs_f64();
            let sim_pos_secs = s.anchor_position.as_secs_f64() + (elapsed * s.playback_rate);
            let new_pos_secs = new_pos.as_secs_f64();
            let diff = (sim_pos_secs - new_pos_secs).abs();

            let is_seek = diff > 1.5; // Threshold: 1.5s (Ignores jitter, accepts seeks)
            let state_changed = s.is_playing != new_playing || (s.playback_rate - new_rate).abs() > 0.01;
            let song_changed = s.duration != new_dur;

            // SYNC POLICY:
            // 1. Song Change / State Change -> Sync immediately.
            // 2. Seek (Large Jump) -> Sync immediately.
            // 3. Jitter (Small Jump) -> Ignore (Keep simulating).
            
            if state_changed || song_changed || is_seek {
                s.anchor_position = new_pos;
                s.last_updated_time = now;
            } else {
            }

            // Always update metadata
            s.duration = new_dur;
            s.playback_rate = if new_playing { new_rate } else { 0.0 };
            s.is_playing = new_playing;
        }
    }
    
    // Public method for Manual Sync
    pub fn force_sync(&self) {
        if let Ok(session) = self.manager.GetCurrentSession() {
            Self::update_timeline_and_status(&session, &self.state);
        }
    }
    
    // ... toggle_play, next, prev ... 

    pub async fn toggle_play(&self) {
        if let Ok(session) = self.manager.GetCurrentSession() {
             if let Ok(info) = session.GetPlaybackInfo() {
                 if let Ok(status) = info.PlaybackStatus() {
                     if status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing {
                         let _ = session.TryPauseAsync().ok();
                     } else {
                         let _ = session.TryPlayAsync().ok();
                     }
                 }
             }
        }
    }

    pub async fn next(&self) {
        if let Ok(session) = self.manager.GetCurrentSession() {
            let _ = session.TrySkipNextAsync().ok();
        }
    }

    pub async fn prev(&self) {
        if let Ok(session) = self.manager.GetCurrentSession() {
            let _ = session.TrySkipPreviousAsync().ok();
        }
    }

    fn setup_listeners(&self) -> Result<(), windows::core::Error> {
        let ui_handle = self.ui_handle.clone();
        let manager = self.manager.clone();
        let state = self.state.clone();

        // Listen for session changes
        self.manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
             Self::handle_session_change(&manager, &ui_handle, &state);
             Ok(())
        }))?;

        Ok(())
    }

    fn handle_session_change(
        manager: &GlobalSystemMediaTransportControlsSessionManager,
        ui_handle: &Weak<AppWindow>,
        state: &Arc<Mutex<MediaState>>,
    ) {
        if let Ok(session) = manager.GetCurrentSession() {
            let ui_handle_cloned = ui_handle.clone();
            let state_cloned = state.clone();
            
            // 1. Media Properties (Song Change)
            let session_clone_1 = session.clone();
            let state_clone_1 = state.clone();
            let _ = session.MediaPropertiesChanged(&TypedEventHandler::new(move |sender, _| {
                // Fetch Timeline + Status immediately
                if let Some(s) = &*sender {
                    Self::update_timeline_and_status(s, &state_clone_1);
                }
                // Fetch Metadata (Async)
                if let Some(s) = &*sender {
                    Self::update_media_metadata(s, &ui_handle_cloned);
                }
                Ok(())
            }));

            // 2. Playback Info (Pause/Play)
            let ui_handle_cloned_2 = ui_handle.clone();
            let state_clone_2 = state.clone();
            let _ = session.PlaybackInfoChanged(&TypedEventHandler::new(move |sender, _| {
                if let Some(s) = &*sender {
                     // Update Timeline + Status
                    Self::update_timeline_and_status(s, &state_clone_2);
                     // Update UI Play/Pause Icon
                    Self::update_playback_ui(s, &ui_handle_cloned_2);
                }
                Ok(())
            }));
            
            // 3. Timeline Properties (Seek Detection)
            // RESTORED: Needed to detect manual seeks (skipping forward)
            let state_clone_3 = state.clone();
            let _ = session.TimelinePropertiesChanged(&TypedEventHandler::new(move |sender, _| {
                if let Some(s) = &*sender {
                    Self::update_timeline_and_status(s, &state_clone_3);
                }
                Ok(())
            }));

            // Initial Update
            Self::update_timeline_and_status(&session, state);
            Self::update_media_metadata(&session, ui_handle);
            Self::update_playback_ui(&session, ui_handle);

        } else {
             // No session
             if let Ok(mut s) = state.lock() {
                 s.is_playing = false;
                 s.playback_rate = 0.0;
             }
             let ui_handle = ui_handle.clone();
             let _ = slint::invoke_from_event_loop(move || {
                 if let Some(ui) = ui_handle.upgrade() {
                     ui.set_media_title("No Media".into());
                     ui.set_media_artist("".into());
                     ui.set_media_playing(false);
                     ui.set_media_progress(0.0);
                     ui.set_media_image(Image::default());
                     ui.set_has_media_image(false);
                 }
             });
        }
    }

    async fn get_media_cover(
        props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties
    ) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
        let thumb_ref = props.Thumbnail().ok()?;
        let stream = thumb_ref.OpenReadAsync().ok()?.await.ok()?;
        let size = stream.Size().ok()? as u32;
        
        if size == 0 { return None; }

        let reader = DataReader::CreateDataReader(&stream).ok()?;
        reader.LoadAsync(size).ok()?.await.ok()?;
        
        let mut buffer = vec![0u8; size as usize];
        reader.ReadBytes(&mut buffer).ok()?;
        
        let img = image::load_from_memory(&buffer).ok()?;
        let rgba = img.into_rgba8();
        let width = rgba.width();
        let height = rgba.height();
        
        Some(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba.as_raw(), width, height))
    }

    fn update_media_metadata(
        session: &GlobalSystemMediaTransportControlsSession,
        ui_handle: &Weak<AppWindow>,
    ) {
        let session = session.clone();
        let ui_handle = ui_handle.clone();
        
        std::thread::spawn(move || {
            if let Ok(async_op) = session.TryGetMediaPropertiesAsync() {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    if let Ok(props) = rt.block_on(async { async_op.await }) {
                         let title = props.Title().unwrap_or_default().to_string();
                         let artist = props.Artist().unwrap_or_default().to_string();
                         
                         let image_buffer = rt.block_on(Self::get_media_cover(&props));

                         let _ = slint::invoke_from_event_loop(move || {
                             if let Some(ui) = ui_handle.upgrade() {
                                 ui.set_media_title(title.into());
                                 ui.set_media_artist(artist.into());
                                 if let Some(buffer) = image_buffer {
                                     ui.set_media_image(Image::from_rgba8(buffer));
                                     ui.set_has_media_image(true);
                                 } else {
                                     ui.set_media_image(Image::default());
                                     ui.set_has_media_image(false);
                                 }
                             }
                         });
                    }
                }
            }
        });
    }

    fn update_playback_ui(
        session: &GlobalSystemMediaTransportControlsSession,
        ui_handle: &Weak<AppWindow>,
    ) {
        if let Ok(info) = session.GetPlaybackInfo() {
            if let Ok(status) = info.PlaybackStatus() {
                let is_playing = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
                 let ui_handle = ui_handle.clone();
                 let _ = slint::invoke_from_event_loop(move || {
                     if let Some(ui) = ui_handle.upgrade() {
                        ui.set_media_playing(is_playing);
                     }
                 });
            }
        }
    }
    
    fn update_current_session(&self) {
        Self::handle_session_change(&self.manager, &self.ui_handle, &self.state);
    }
}
