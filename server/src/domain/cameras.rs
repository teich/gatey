use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{watch, Mutex, Notify};

use crate::config::Config;
use crate::error::AppError;

const SNAPSHOT_MAX_AGE: Duration = Duration::from_secs(30);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(12);
const LIVE_IDLE_GRACE: Duration = Duration::from_secs(10);
const MAX_SNAPSHOT_BYTES: usize = 5 * 1024 * 1024;
const CAMERA_NAMES: [&str; 2] = ["person", "road"];

#[derive(Clone)]
pub struct CachedFrame {
    pub bytes: Arc<Vec<u8>>,
    pub captured_at: chrono::DateTime<chrono::Utc>,
    pub instant: Instant,
}

struct CameraSlot {
    frame_tx: watch::Sender<Option<CachedFrame>>,
    last_error: Mutex<Option<String>>,
    live_viewers: Arc<AtomicUsize>,
    live_notify: Arc<Notify>,
}

pub struct LiveFrameSubscription {
    pub rx: watch::Receiver<Option<CachedFrame>>,
    viewers: Arc<AtomicUsize>,
    notify: Arc<Notify>,
}

impl Drop for LiveFrameSubscription {
    fn drop(&mut self) {
        self.viewers.fetch_sub(1, Ordering::Relaxed);
        self.notify.notify_one();
    }
}

/// Hybrid camera manager combining instant snapshots with live MJPEG video:
/// 1. An always-warm keyframe-only worker (`-skip_frame nokey -fps_mode passthrough`,
///    ~1 frame every 3s, <1% CPU) keeps the latest JPEG hot in RAM so both `/snapshot`
///    and the first frame of `/stream` slam into place in <1ms.
/// 2. While >=1 viewer is connected to `/stream`, an on-demand 5 fps MJPEG worker
///    broadcasts live motion frames to every viewer via the same `watch` channel,
///    then exits cleanly 10s after the last viewer disconnects.
#[derive(Clone)]
pub struct CameraManager {
    config: Arc<Config>,
    slots: Arc<Mutex<HashMap<String, Arc<CameraSlot>>>>,
}

impl CameraManager {
    pub fn new(config: Arc<Config>) -> Self {
        Self {
            config,
            slots: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn get_or_create_slot(&self, camera: &str) -> Arc<CameraSlot> {
        let mut map = self.slots.lock().await;
        map.entry(camera.to_string())
            .or_insert_with(|| {
                let (frame_tx, _) = watch::channel(None);
                Arc::new(CameraSlot {
                    frame_tx,
                    last_error: Mutex::new(None),
                    live_viewers: Arc::new(AtomicUsize::new(0)),
                    live_notify: Arc::new(Notify::new()),
                })
            })
            .clone()
    }

    /// Starts the always-warm keyframe worker and on-demand live-stream supervisor
    /// for every configured camera.
    pub fn spawn_workers(&self, shutdown_rx: watch::Receiver<bool>) {
        for cam in CAMERA_NAMES {
            let Some(url) = self.config.camera_url(cam).map(str::to_string) else {
                continue;
            };
            let mgr = self.clone();
            let insecure = self.config.camera_insecure_tls;
            let cam_name = cam.to_string();
            let rx1 = shutdown_rx.clone();
            let rx2 = shutdown_rx.clone();
            let url2 = url.clone();
            let cam_name2 = cam_name.clone();

            tokio::spawn(async move {
                let slot = mgr.get_or_create_slot(&cam_name).await;
                supervise_keyframe_worker(cam_name, url, insecure, slot.clone(), rx1).await;
            });

            let mgr2 = self.clone();
            tokio::spawn(async move {
                let slot = mgr2.get_or_create_slot(&cam_name2).await;
                supervise_live_worker(cam_name2, url2, insecure, slot, rx2).await;
            });
        }
    }

    pub async fn get_snapshot(&self, camera: &str) -> Result<CachedFrame, AppError> {
        let _url = self
            .config
            .camera_url(camera)
            .ok_or_else(|| AppError::NotFound("Camera not found.".to_string()))?;

        let slot = self.get_or_create_slot(camera).await;
        let mut rx = slot.frame_tx.subscribe();

        if let Some(frame) = rx.borrow().clone()
            && frame.instant.elapsed() <= SNAPSHOT_MAX_AGE
        {
            return Ok(frame);
        }

        let deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let msg = slot
                    .last_error
                    .lock()
                    .await
                    .clone()
                    .unwrap_or_else(|| "Camera capture timed out.".to_string());
                return Err(AppError::ServiceUnavailable(msg));
            }
            if tokio::time::timeout(remaining, rx.changed()).await.is_err() {
                return Err(AppError::ServiceUnavailable(
                    "Camera capture timed out.".to_string(),
                ));
            }
            if let Some(frame) = rx.borrow().clone()
                && frame.instant.elapsed() <= SNAPSHOT_MAX_AGE
            {
                return Ok(frame);
            }
        }
    }

    pub async fn subscribe_live(&self, camera: &str) -> Result<LiveFrameSubscription, AppError> {
        let _url = self
            .config
            .camera_url(camera)
            .ok_or_else(|| AppError::NotFound("Camera not found.".to_string()))?;

        let slot = self.get_or_create_slot(camera).await;
        slot.live_viewers.fetch_add(1, Ordering::Relaxed);
        slot.live_notify.notify_one();

        Ok(LiveFrameSubscription {
            rx: slot.frame_tx.subscribe(),
            viewers: slot.live_viewers.clone(),
            notify: slot.live_notify.clone(),
        })
    }
}

async fn supervise_keyframe_worker(
    name: String,
    url: String,
    insecure_tls: bool,
    slot: Arc<CameraSlot>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut backoff_secs = 1u64;
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        // Only publish keyframes when no live 5fps worker is actively feeding frames,
        // or if the cached frame is stale (>4s).
        let got_frame = run_ffmpeg(
            &url,
            insecure_tls,
            StreamMode::KeyframeOnly,
            &slot,
            shutdown_rx.clone(),
            None,
        )
        .await;
        if *shutdown_rx.borrow() {
            break;
        }
        backoff_secs = if got_frame {
            1
        } else {
            (backoff_secs * 2).min(15)
        };
        tracing::warn!(camera = %name, retry_in_secs = backoff_secs, "Keyframe camera worker exited; reconnecting");
        tokio::select! {
            _ = shutdown_rx.changed() => break,
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
        }
    }
}

async fn supervise_live_worker(
    name: String,
    url: String,
    insecure_tls: bool,
    slot: Arc<CameraSlot>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut backoff_secs = 1u64;
    loop {
        // Sleep with zero CPU while nobody is watching live video.
        while slot.live_viewers.load(Ordering::Relaxed) == 0 {
            if *shutdown_rx.borrow() {
                return;
            }
            tokio::select! {
                _ = shutdown_rx.changed() => return,
                _ = slot.live_notify.notified() => {}
            }
        }
        if *shutdown_rx.borrow() {
            return;
        }

        tracing::info!(camera = %name, "Starting live 5fps camera stream");
        let got_frame = run_ffmpeg(
            &url,
            insecure_tls,
            StreamMode::Live5Fps,
            &slot,
            shutdown_rx.clone(),
            Some((slot.live_viewers.clone(), slot.live_notify.clone())),
        )
        .await;
        if *shutdown_rx.borrow() {
            return;
        }
        if slot.live_viewers.load(Ordering::Relaxed) == 0 {
            tracing::info!(camera = %name, "Stopped idle live camera stream");
            backoff_secs = 1;
            continue;
        }
        backoff_secs = if got_frame {
            1
        } else {
            (backoff_secs * 2).min(10)
        };
        tokio::select! {
            _ = shutdown_rx.changed() => return,
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamMode {
    KeyframeOnly,
    Live5Fps,
}

async fn run_ffmpeg(
    url: &str,
    insecure_tls: bool,
    mode: StreamMode,
    slot: &Arc<CameraSlot>,
    mut shutdown_rx: watch::Receiver<bool>,
    idle_watch: Option<(Arc<AtomicUsize>, Arc<Notify>)>,
) -> bool {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-rtsp_transport", "tcp"]);
    if insecure_tls {
        cmd.args(["-tls_verify", "0"]);
    }
    match mode {
        StreamMode::KeyframeOnly => {
            cmd.args([
                "-skip_frame",
                "nokey",
                "-i",
                url,
                "-an",
                "-fps_mode",
                "passthrough",
                "-vf",
                "scale=960:-2",
                "-q:v",
                "7",
                "-f",
                "image2pipe",
                "-vcodec",
                "mjpeg",
                "pipe:1",
            ]);
        }
        StreamMode::Live5Fps => {
            cmd.args([
                "-i",
                url,
                "-an",
                "-vf",
                "fps=5,scale=960:-2",
                "-q:v",
                "8",
                "-f",
                "image2pipe",
                "-vcodec",
                "mjpeg",
                "pipe:1",
            ]);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            *slot.last_error.lock().await = Some(format!("Camera capture could not start: {err}"));
            return false;
        }
    };

    let Some(mut stdout) = child.stdout.take() else {
        *slot.last_error.lock().await = Some("Camera capture pipe unavailable.".to_string());
        return false;
    };

    let mut buf: Vec<u8> = Vec::with_capacity(128 * 1024);
    let mut chunk = [0u8; 16 * 1024];
    let mut got_any_frame = false;
    let mut zero_viewers_since: Option<Instant> = None;

    loop {
        if let Some((ref viewers, _)) = idle_watch {
            if viewers.load(Ordering::Relaxed) == 0 {
                let since = *zero_viewers_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= LIVE_IDLE_GRACE {
                    let _ = child.kill().await;
                    break;
                }
            } else {
                zero_viewers_since = None;
            }
        }

        let read_timeout = if idle_watch.is_some() {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(20)
        };
        let read_fut = tokio::time::timeout(read_timeout, stdout.read(&mut chunk));

        tokio::select! {
            _ = shutdown_rx.changed() => {
                let _ = child.kill().await;
                break;
            }
            read_res = read_fut => match read_res {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.len() > MAX_SNAPSHOT_BYTES * 2 {
                        buf.clear();
                        continue;
                    }
                    while let Some(frame) = extract_jpeg(&mut buf) {
                        if frame.len() <= MAX_SNAPSHOT_BYTES {
                            got_any_frame = true;
                            // Avoid overwriting fresh live 5fps frames with slower keyframe snapshots.
                            let skip_publish = mode == StreamMode::KeyframeOnly
                                && slot.live_viewers.load(Ordering::Relaxed) > 0
                                && slot
                                    .frame_tx
                                    .borrow()
                                    .as_ref()
                                    .is_some_and(|f| f.instant.elapsed() < Duration::from_secs(2));
                            if !skip_publish {
                                let _ = slot.frame_tx.send(Some(CachedFrame {
                                    bytes: Arc::new(frame),
                                    captured_at: chrono::Utc::now(),
                                    instant: Instant::now(),
                                }));
                            }
                            *slot.last_error.lock().await = None;
                        }
                    }
                }
                Ok(Err(_)) => {
                    let _ = child.kill().await;
                    break;
                }
                Err(_) => {
                    // For KeyframeOnly, a 20s silence means a stalled RTSP stream; reconnect.
                    // For Live5Fps, a 2s tick just lets us re-check the idle viewer timer.
                    if idle_watch.is_none() {
                        let _ = child.kill().await;
                        break;
                    }
                }
            }
        }
    }

    let _ = child.wait().await;
    got_any_frame
}

/// Extracts one complete JPEG (`FF D8 ... FF D9`) from a streaming MJPEG buffer.
fn extract_jpeg(buf: &mut Vec<u8>) -> Option<Vec<u8>> {
    let start = buf.windows(2).position(|w| w == [0xff, 0xd8])?;
    if start > 0 {
        buf.drain(..start);
    }
    let end_rel = buf[2..].windows(2).position(|w| w == [0xff, 0xd9])?;
    let end = 2 + end_rel + 2;
    Some(buf.drain(..end).collect())
}

#[cfg(test)]
mod tests {
    use super::extract_jpeg;

    #[test]
    fn extracts_complete_jpeg_from_stream() {
        let mut stream = vec![0x00, 0x01, 0xff, 0xd8, 0x11, 0x22, 0xff, 0xd9, 0xff, 0xd8, 0x33];
        let first = extract_jpeg(&mut stream).unwrap();
        assert_eq!(first, vec![0xff, 0xd8, 0x11, 0x22, 0xff, 0xd9]);
        assert!(extract_jpeg(&mut stream).is_none());
        stream.extend_from_slice(&[0x44, 0xff, 0xd9]);
        let second = extract_jpeg(&mut stream).unwrap();
        assert_eq!(second, vec![0xff, 0xd8, 0x33, 0x44, 0xff, 0xd9]);
    }
}
