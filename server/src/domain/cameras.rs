use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{Mutex, Notify};

use crate::config::Config;
use crate::error::AppError;

const SNAPSHOT_MAX_AGE: Duration = Duration::from_secs(4);
const IDLE_SHUTDOWN: Duration = Duration::from_secs(60);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_SNAPSHOT_BYTES: usize = 5 * 1024 * 1024;

#[derive(Clone)]
pub struct CachedFrame {
    pub bytes: Arc<Vec<u8>>,
    pub captured_at: chrono::DateTime<chrono::Utc>,
    pub instant: Instant,
}

struct CameraWorkerState {
    latest: Option<CachedFrame>,
    last_requested: Instant,
    running: bool,
    last_error: Option<String>,
    notify: Arc<Notify>,
}

/// Demand-driven warm FFmpeg frame grabber per camera:
/// - Starts on first snapshot request, emitting keyframes at ~0.5 fps into memory
/// - Subsequent snapshot requests return in <5ms while warm
/// - Automatically terminates FFmpeg after 60s of zero viewers
#[derive(Clone)]
pub struct CameraManager {
    config: Arc<Config>,
    workers: Arc<Mutex<HashMap<String, Arc<Mutex<CameraWorkerState>>>>>,
}

impl CameraManager {
    pub fn new(config: Arc<Config>) -> Self {
        Self {
            config,
            workers: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn get_snapshot(&self, camera: &str) -> Result<CachedFrame, AppError> {
        let url = self
            .config
            .camera_url(camera)
            .ok_or_else(|| AppError::NotFound("Camera not found.".to_string()))?
            .to_string();

        let worker = {
            let mut map = self.workers.lock().await;
            map.entry(camera.to_string())
                .or_insert_with(|| {
                    Arc::new(Mutex::new(CameraWorkerState {
                        latest: None,
                        last_requested: Instant::now(),
                        running: false,
                        last_error: None,
                        notify: Arc::new(Notify::new()),
                    }))
                })
                .clone()
        };

        let (need_spawn, notify) = {
            let mut st = worker.lock().await;
            st.last_requested = Instant::now();
            if let Some(frame) = &st.latest
                && frame.instant.elapsed() <= SNAPSHOT_MAX_AGE
            {
                return Ok(frame.clone());
            }
            let spawn = !st.running;
            if spawn {
                st.running = true;
                st.last_error = None;
            }
            (spawn, st.notify.clone())
        };

        if need_spawn {
            let insecure = self.config.camera_insecure_tls;
            let w_clone = worker.clone();
            tokio::spawn(async move {
                run_camera_worker(url, insecure, w_clone).await;
            });
        }

        // Wait for a fresh frame or timeout.
        let deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
        loop {
            {
                let st = worker.lock().await;
                if let Some(frame) = &st.latest
                    && frame.instant.elapsed() <= SNAPSHOT_MAX_AGE
                {
                    return Ok(frame.clone());
                }
                if !st.running {
                    let msg = st
                        .last_error
                        .clone()
                        .unwrap_or_else(|| "Camera snapshot is unavailable.".to_string());
                    return Err(AppError::ServiceUnavailable(msg));
                }
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(AppError::ServiceUnavailable(
                    "Camera capture timed out.".to_string(),
                ));
            }
            let _ = tokio::time::timeout(remaining, notify.notified()).await;
        }
    }
}

async fn run_camera_worker(url: String, insecure_tls: bool, state: Arc<Mutex<CameraWorkerState>>) {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-rtsp_transport", "tcp"]);
    if insecure_tls {
        cmd.args(["-tls_verify", "0"]);
    }
    // Wait for keyframes to avoid corrupt HEVC P-frame JPEGs, then emit MJPEG frames continuously.
    cmd.args([
        "-skip_frame",
        "nokey",
        "-i",
        &url,
        "-an",
        "-vf",
        "fps=0.5",
        "-q:v",
        "4",
        "-f",
        "image2pipe",
        "-vcodec",
        "mjpeg",
        "pipe:1",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            let mut st = state.lock().await;
            st.running = false;
            st.last_error = Some(format!("Camera capture could not start: {err}"));
            st.notify.notify_waiters();
            return;
        }
    };

    let Some(mut stdout) = child.stdout.take() else {
        let mut st = state.lock().await;
        st.running = false;
        st.last_error = Some("Camera capture pipe unavailable.".to_string());
        st.notify.notify_waiters();
        return;
    };

    let mut buf: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut chunk = [0u8; 16 * 1024];

    loop {
        // Check idle timeout periodically
        let idle = {
            let st = state.lock().await;
            st.last_requested.elapsed() > IDLE_SHUTDOWN
        };
        if idle {
            let _ = child.kill().await;
            break;
        }

        let read_res = tokio::time::timeout(Duration::from_secs(5), stdout.read(&mut chunk)).await;
        match read_res {
            Ok(Ok(0)) => break, // EOF
            Ok(Ok(n)) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > MAX_SNAPSHOT_BYTES * 2 {
                    buf.clear();
                    continue;
                }
                while let Some(frame) = extract_jpeg(&mut buf) {
                    if frame.len() <= MAX_SNAPSHOT_BYTES {
                        let mut st = state.lock().await;
                        st.latest = Some(CachedFrame {
                            bytes: Arc::new(frame),
                            captured_at: chrono::Utc::now(),
                            instant: Instant::now(),
                        });
                        st.last_error = None;
                        st.notify.notify_waiters();
                    }
                }
            }
            Ok(Err(_)) => break,
            Err(_) => continue, // read timeout: loop back to check idle timer
        }
    }

    let _ = child.wait().await;
    let mut st = state.lock().await;
    st.running = false;
    st.notify.notify_waiters();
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
