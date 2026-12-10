use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct MediaStatus {
    pub has_active_media: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub source_app_id: String,
    pub metadata_missing: bool,
    #[serde(default)]
    pub lookup_failed: bool,
}

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_future::{AsyncStatus, IAsyncOperation};

static LOGGED_REQUEST_ASYNC_ERR: AtomicBool = AtomicBool::new(false);
static LOGGED_JOIN_ERR: AtomicBool = AtomicBool::new(false);

const WINRT_TIMEOUT: Duration = Duration::from_secs(2);

fn join_with_timeout<T: windows::core::RuntimeType>(
    op: &IAsyncOperation<T>,
) -> windows::core::Result<T> {
    let deadline = Instant::now() + WINRT_TIMEOUT;
    while op.Status()? == AsyncStatus::Started {
        if Instant::now() >= deadline {
            let _ = op.Cancel();
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x80004004u32 as i32,
            )));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    op.GetResults()
}

pub fn get_current_media_status() -> MediaStatus {
    // Ensure WinRT apartment is initialized on the current thread
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(
            windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
        );
    }

    let manager_async = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
        Ok(m) => {
            LOGGED_REQUEST_ASYNC_ERR.store(false, Ordering::Relaxed);
            m
        }
        Err(e) => {
            if !LOGGED_REQUEST_ASYNC_ERR.swap(true, Ordering::Relaxed) {
                eprintln!("[media_hook] WinRT RequestAsync failed (logged once): {e:?}");
            }
            return MediaStatus {
                lookup_failed: true,
                ..MediaStatus::default()
            };
        }
    };

    let manager = match join_with_timeout(&manager_async) {
        Ok(m) => {
            LOGGED_JOIN_ERR.store(false, Ordering::Relaxed);
            m
        }
        Err(e) => {
            if !LOGGED_JOIN_ERR.swap(true, Ordering::Relaxed) {
                eprintln!("[media_hook] SessionManager join failed (logged once): {e:?}");
            }
            return MediaStatus {
                lookup_failed: true,
                ..MediaStatus::default()
            };
        }
    };

    let current_session: GlobalSystemMediaTransportControlsSession = match manager.GetCurrentSession() {
        Ok(s) => s,
        Err(e) if e.code().is_err() => {
            return MediaStatus {
                lookup_failed: true,
                ..MediaStatus::default()
            };
        }
        Err(_) => return MediaStatus::default(),
    };

    let source_app_id = current_session
        .SourceAppUserModelId()
        .map(|s| s.to_string())
        .unwrap_or_default();

    let mut is_playing = false;
    let mut lookup_failed = false;
    match current_session.GetPlaybackInfo() {
        Ok(playback_info) => match playback_info.PlaybackStatus() {
            Ok(status) => {
                is_playing =
                    status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
            }
            Err(_) => {
                lookup_failed = true;
            }
        },
        Err(_) => {
            lookup_failed = true;
        }
    }

    let mut title = String::new();
    let mut artist = String::new();
    let mut metadata_missing = false;

    if let Ok(props_async) = current_session.TryGetMediaPropertiesAsync() {
        if let Ok(props) = join_with_timeout(&props_async) {
            title = props.Title().map(|s| s.to_string()).unwrap_or_default();
            artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
        } else {
            metadata_missing = is_playing;
        }
    } else {
        metadata_missing = is_playing;
    }

    if is_playing && title.trim().is_empty() {
        metadata_missing = true;
    }

    MediaStatus {
        has_active_media: true,
        is_playing,
        title,
        artist,
        source_app_id,
        metadata_missing,
        lookup_failed,
    }
}
