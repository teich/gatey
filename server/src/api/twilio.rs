use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;

use crate::domain::twilio::{handle_voice, handle_voice_confirm};
use crate::AppState;

pub async fn voice(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    handle_voice(&state, &headers, &body).await
}

pub async fn voice_confirm(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    handle_voice_confirm(&state, &headers, &body).await
}
