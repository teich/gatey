use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct FakeUser {
    pub id: String,
    pub first_name: String,
    pub last_name: String,
    pub status: String,
    pub pin: Option<String>,
    pub policies: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct FakeVisitor {
    pub id: String,
    pub first_name: String,
    pub last_name: String,
    pub status: String,
    pub start_time: i64,
    pub end_time: i64,
    pub pin: Option<String>,
    pub week_schedule: Option<Value>,
}

#[derive(Default)]
pub struct FakeUnifiState {
    pub door_id: String,
    pub door_name: String,
    pub door_position: String,
    pub door_relay: String,
    pub unlock_calls: Vec<Value>,
    pub lock_rule_calls: Vec<Value>,
    pub users: Vec<FakeUser>,
    pub visitors: Vec<FakeVisitor>,
    pub policies: Vec<(String, String)>,
    pub logs: Vec<Value>,
    pub next_id: u64,
    pub fail_next_visitor_pin_assign: bool,
    pub fail_next_unlock: bool,
}

impl FakeUnifiState {
    pub fn new() -> Self {
        Self {
            door_id: "door-gate-1".to_string(),
            door_name: "Gate".to_string(),
            door_position: "close".to_string(),
            door_relay: "lock".to_string(),
            policies: vec![("pol-res".to_string(), "Resident Gate".to_string())],
            next_id: 1,
            ..Default::default()
        }
    }

    fn all_active_pins(&self) -> HashSet<String> {
        let mut pins = HashSet::new();
        for u in &self.users {
            if let Some(p) = &u.pin {
                pins.insert(p.clone());
            }
        }
        // Models UniFi's real quirk: even CANCELLED visitors retain their PIN until explicitly removed!
        for v in &self.visitors {
            if let Some(p) = &v.pin {
                pins.insert(p.clone());
            }
        }
        pins
    }
}

pub struct FakeUnifiServer {
    pub base_url: String,
    pub state: Arc<Mutex<FakeUnifiState>>,
}

impl FakeUnifiServer {
    pub async fn start() -> Self {
        let state = Arc::new(Mutex::new(FakeUnifiState::new()));
        let app = Router::new()
            .route("/api/v1/developer/doors", get(get_doors))
            .route("/api/v1/developer/doors/{id}/unlock", put(unlock_door))
            .route("/api/v1/developer/doors/{id}/lock_rule", put(lock_rule))
            .route("/api/v1/developer/users", get(list_users).post(create_user))
            .route("/api/v1/developer/users/{id}/access_policies", put(set_user_policies))
            .route(
                "/api/v1/developer/users/{id}/pin_codes",
                put(set_user_pin).delete(del_user_pin),
            )
            .route("/api/v1/developer/access_policies", get(list_policies))
            .route("/api/v1/developer/visitors", get(list_visitors).post(create_visitor))
            .route("/api/v1/developer/visitors/{id}", delete(delete_visitor))
            .route(
                "/api/v1/developer/visitors/{id}/pin_codes",
                put(set_visitor_pin).delete(del_visitor_pin),
            )
            .route("/api/v1/developer/credentials/pin_codes", post(gen_pin))
            .route("/api/v1/developer/system/logs", post(system_logs))
            .with_state(state.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        Self {
            base_url: format!("http://{addr}/api/v1/developer"),
            state,
        }
    }
}

fn ok(data: Value) -> (StatusCode, Json<Value>) {
    (StatusCode::OK, Json(json!({ "code": "SUCCESS", "data": data })))
}

fn err(status: StatusCode, msg: &str) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "code": "CODE_ERROR", "msg": msg })))
}

async fn get_doors(State(st): State<Arc<Mutex<FakeUnifiState>>>) -> (StatusCode, Json<Value>) {
    let s = st.lock().unwrap();
    ok(json!([{
        "id": s.door_id,
        "name": s.door_name,
        "type": "door",
        "is_bind_hub": true,
        "door_position_status": s.door_position,
        "door_lock_relay_status": s.door_relay,
    }]))
}

async fn unlock_door(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Path(_id): Path<String>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    if s.fail_next_unlock {
        s.fail_next_unlock = false;
        return err(StatusCode::INTERNAL_SERVER_ERROR, "Controller error");
    }
    s.unlock_calls.push(body);
    s.door_relay = "unlock".to_string();
    ok(json!("success"))
}

async fn lock_rule(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Path(_id): Path<String>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    s.lock_rule_calls.push(body.clone());
    if body.get("type").and_then(|v| v.as_str()) == Some("lock_now") {
        s.door_position = "close".to_string();
        s.door_relay = "lock".to_string();
    } else {
        s.door_position = "open".to_string();
        s.door_relay = "unlock".to_string();
    }
    ok(json!("success"))
}

async fn list_users(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let s = st.lock().unwrap();
    let page_num: usize = q.get("page_num").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    let page_size: usize = q.get("page_size").and_then(|v| v.parse().ok()).unwrap_or(100);
    let total = s.users.len();
    let start = (page_num - 1) * page_size;
    let slice: Vec<Value> = s
        .users
        .iter()
        .skip(start)
        .take(page_size)
        .map(|u| {
            json!({
                "id": u.id,
                "first_name": u.first_name,
                "last_name": u.last_name,
                "full_name": format!("{} {}", u.first_name, u.last_name),
                "status": u.status,
                "pin_code": u.pin.as_ref().map(|p| json!({ "token": p })),
                "access_policies": u.policies.iter().map(|n| json!({ "name": n })).collect::<Vec<_>>(),
                "nfc_cards": [],
            })
        })
        .collect();
    (
        StatusCode::OK,
        Json(json!({
            "code": "SUCCESS",
            "data": slice,
            "pagination": { "page_num": page_num, "page_size": page_size, "total": total }
        })),
    )
}

async fn create_user(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    let id = format!("unifi-u-{}", s.next_id);
    s.next_id += 1;
    s.users.push(FakeUser {
        id: id.clone(),
        first_name: body.get("first_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        last_name: body.get("last_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        status: "ACTIVE".to_string(),
        pin: None,
        policies: Vec::new(),
    });
    ok(json!({ "id": id }))
}

async fn set_user_policies(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    let pol_map: HashMap<String, String> = s.policies.iter().cloned().collect();
    let ids: Vec<String> = body
        .get("access_policy_ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if let Some(u) = s.users.iter_mut().find(|u| u.id == id) {
        u.policies = ids
            .into_iter()
            .filter_map(|pid| pol_map.get(&pid).cloned())
            .collect();
        ok(json!(null))
    } else {
        err(StatusCode::NOT_FOUND, "User not found")
    }
}

async fn set_user_pin(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    let pin = body.get("pin_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let conflict = s.all_active_pins().contains(&pin)
        && !s.users.iter().any(|u| u.id == id && u.pin.as_deref() == Some(&pin));
    if conflict {
        return err(StatusCode::CONFLICT, "PIN code already exists");
    }
    if let Some(u) = s.users.iter_mut().find(|u| u.id == id) {
        u.pin = Some(pin);
        ok(json!(null))
    } else {
        err(StatusCode::NOT_FOUND, "User not found")
    }
}

async fn del_user_pin(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Path(id): Path<String>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    if let Some(u) = s.users.iter_mut().find(|u| u.id == id) {
        u.pin = None;
    }
    ok(json!(null))
}

async fn list_policies(State(st): State<Arc<Mutex<FakeUnifiState>>>) -> (StatusCode, Json<Value>) {
    let s = st.lock().unwrap();
    let arr: Vec<Value> = s
        .policies
        .iter()
        .map(|(id, name)| json!({ "id": id, "name": name }))
        .collect();
    ok(Value::Array(arr))
}

async fn list_visitors(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let s = st.lock().unwrap();
    let page_num: usize = q.get("page_num").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    let page_size: usize = q.get("page_size").and_then(|v| v.parse().ok()).unwrap_or(100);
    let total = s.visitors.len();
    let start = (page_num - 1) * page_size;
    let slice: Vec<Value> = s
        .visitors
        .iter()
        .skip(start)
        .take(page_size)
        .map(|v| {
            json!({
                "id": v.id,
                "first_name": v.first_name,
                "last_name": v.last_name,
                "status": v.status,
                "start_time": v.start_time,
                "end_time": v.end_time,
                "pin_code": v.pin,
                "resources": [{ "name": s.door_name, "type": "door" }],
            })
        })
        .collect();
    (
        StatusCode::OK,
        Json(json!({
            "code": "SUCCESS",
            "data": slice,
            "pagination": { "page_num": page_num, "page_size": page_size, "total": total }
        })),
    )
}

async fn create_visitor(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    let id = format!("unifi-v-{}", s.next_id);
    s.next_id += 1;
    s.visitors.push(FakeVisitor {
        id: id.clone(),
        first_name: body.get("first_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        last_name: body.get("last_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        status: "VISITING".to_string(),
        start_time: body.get("start_time").and_then(|v| v.as_i64()).unwrap_or(0),
        end_time: body.get("end_time").and_then(|v| v.as_i64()).unwrap_or(0),
        pin: None,
        week_schedule: body.get("week_schedule").cloned(),
    });
    ok(json!({ "id": id }))
}

async fn delete_visitor(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Path(id): Path<String>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    // UniFi marks deleted visitors as CANCELLED and preserves their PIN unless removed first!
    if let Some(v) = s.visitors.iter_mut().find(|v| v.id == id) {
        v.status = "CANCELLED".to_string();
    }
    ok(json!(null))
}

async fn set_visitor_pin(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    if s.fail_next_visitor_pin_assign {
        s.fail_next_visitor_pin_assign = false;
        return err(StatusCode::INTERNAL_SERVER_ERROR, "Injected PIN assign failure");
    }
    let pin = body.get("pin_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let conflict = s.all_active_pins().contains(&pin)
        && !s.visitors.iter().any(|v| v.id == id && v.pin.as_deref() == Some(&pin));
    if conflict {
        return err(StatusCode::CONFLICT, "PIN code already exists");
    }
    if let Some(v) = s.visitors.iter_mut().find(|v| v.id == id) {
        v.pin = Some(pin);
        ok(json!(null))
    } else {
        err(StatusCode::NOT_FOUND, "Visitor not found")
    }
}

async fn del_visitor_pin(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Path(id): Path<String>,
) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    if let Some(v) = s.visitors.iter_mut().find(|v| v.id == id) {
        v.pin = None;
    }
    ok(json!(null))
}

async fn gen_pin(State(st): State<Arc<Mutex<FakeUnifiState>>>) -> (StatusCode, Json<Value>) {
    let mut s = st.lock().unwrap();
    let used = s.all_active_pins();
    for candidate in 4100..9999 {
        let p = format!("{candidate}");
        if !used.contains(&p) {
            s.next_id += 1;
            return ok(json!(p));
        }
    }
    err(StatusCode::INTERNAL_SERVER_ERROR, "No free PIN")
}

async fn system_logs(
    State(st): State<Arc<Mutex<FakeUnifiState>>>,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let s = st.lock().unwrap();
    let page_num: usize = q.get("page_num").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    let page_size: usize = q.get("page_size").and_then(|v| v.parse().ok()).unwrap_or(100);
    let total = s.logs.len();
    let start = (page_num - 1) * page_size;
    let hits: Vec<Value> = s.logs.iter().skip(start).take(page_size).cloned().collect();
    (
        StatusCode::OK,
        Json(json!({
            "code": "SUCCESS",
            "data": { "hits": hits },
            "pagination": { "page_num": page_num, "page_size": page_size, "total": total }
        })),
    )
}
