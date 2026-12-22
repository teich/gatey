mod fake_unifi;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::{Duration, Utc};
use hmac::{Hmac, Mac};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha1::Sha1;
use tower::ServiceExt;

use fake_unifi::{FakeUnifiServer, FakeUser, FakeVisitor};
use gatey::api::build_router;
use gatey::config::Config;
use gatey::db::migrate_v1::migrate_v1_database;
use gatey::db::Db;
use gatey::domain::access_history::refresh_unifi_inventory;
use gatey::domain::people::{create_household, create_local_user, link_unifi_person_atomic, save_person_pin};
use gatey::AppState;

const ORIGIN: &str = "https://gate.example.com";
const TWILIO_SECRET: &str = "twilio-test-secret";

fn test_config(unifi_base_url: String) -> Config {
    Config {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        db_path: ":memory:".into(),
        base_url: ORIGIN.to_string(),
        app_origin: ORIGIN.to_string(),
        site_name: "Test Gate".to_string(),
        time_zone: chrono_tz::America::Los_Angeles,
        secure_cookies: true,
        unifi_base_url: Some(unifi_base_url),
        unifi_token: Some("test-token".to_string()),
        unifi_door_name: "Gate".to_string(),
        unifi_insecure_tls: false,
        unifi_writes_enabled: true,
        access_history_start: "2020-01-01T00:00:00.000Z".to_string(),
        camera_person_rtsps_url: None,
        camera_road_rtsps_url: None,
        camera_insecure_tls: false,
        twilio_enabled: true,
        twilio_public_base_url: ORIGIN.to_string(),
        twilio_auth_token: Some(TWILIO_SECRET.to_string()),
        twilio_phone_number: "+17075551111".to_string(),
        twilio_tts_voice: "Polly.Joanna-Neural".to_string(),
        admin_email: None,
        admin_username: None,
        admin_name: None,
    }
}

async fn make_app() -> (axum::Router, Arc<AppState>, FakeUnifiServer) {
    let fake = FakeUnifiServer::start().await;
    let db = Db::open_in_memory().unwrap();
    let state = AppState::new(test_config(fake.base_url.clone()), db).unwrap();
    let router = build_router(state.clone());
    (router, state, fake)
}

async fn req_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    bearer: Option<&str>,
    origin: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value, Option<String>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        builder = builder.header(header::COOKIE, c);
    }
    if let Some(b) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {b}"));
    }
    if let Some(o) = origin {
        builder = builder.header(header::ORIGIN, o);
    }
    let req = if let Some(json_body) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json_body.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };

    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let set_cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").to_string());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let val = serde_json::from_slice(&bytes).unwrap_or(json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (status, val, set_cookie)
}

async fn sign_in(app: &axum::Router, identifier: &str, password: &str) -> String {
    let (status, _, cookie) = req_json(
        app,
        Method::POST,
        "/api/auth/sign-in",
        None,
        None,
        Some(ORIGIN),
        Some(json!({ "identifier": identifier, "password": password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    cookie.expect("session cookie")
}

fn sign_twilio(pathname: &str, params: &[(&str, &str)]) -> (String, String) {
    let mut sorted = params.to_vec();
    sorted.sort_by_key(|(k, _)| *k);
    let mut payload = format!("{ORIGIN}{pathname}");
    for (k, v) in &sorted {
        payload.push_str(k);
        payload.push_str(v);
    }
    let mut mac = Hmac::<Sha1>::new_from_slice(TWILIO_SECRET.as_bytes()).unwrap();
    mac.update(payload.as_bytes());
    let sig = BASE64.encode(mac.finalize().into_bytes());
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params.iter().copied())
        .finish();
    (sig, body)
}

#[tokio::test]
async fn cancelled_temporary_code_stays_disabled_after_reload_and_releases_pin() {
    let (app, state, fake) = make_app().await;
    let home = create_household(&state.db, "Smith House", Some("smith")).unwrap();
    create_local_user(&state.db, "Alice Smith", "alice", Some("alice@example.com"), "password123", "resident", Some(&home.id)).unwrap();
    let cookie = sign_in(&app, "alice", "password123").await;

    let starts = Utc::now().to_rfc3339();
    let ends = (Utc::now() + Duration::hours(6)).to_rfc3339();
    let (st, created, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&cookie),
        None,
        Some(ORIGIN),
        Some(json!({ "label": "Plumber", "kind": "temporary", "startsAt": starts, "endsAt": ends })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let code_id = created["code"]["id"].as_str().unwrap().to_string();
    let pin = created["code"]["pin"].as_str().unwrap().to_string();

    // Cancel the guest code
    let (st, _, _) = req_json(
        &app,
        Method::DELETE,
        &format!("/api/gate-codes/{code_id}"),
        Some(&cookie),
        None,
        Some(ORIGIN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Reload: code MUST report disabledAt (the exact v1 bug where revokedAt was missing!)
    let (st, listed, _) = req_json(&app, Method::GET, "/api/gate-codes", Some(&cookie), None, None, None).await;
    assert_eq!(st, StatusCode::OK);
    let item = listed["codes"].as_array().unwrap().iter().find(|c| c["id"] == code_id).unwrap();
    assert!(item["disabledAt"].as_str().is_some(), "cancelled code must persist disabledAt across reload");

    // UniFi visitor must have had its PIN detached before cancellation so the PIN is free again
    let v = fake.state.lock().unwrap().visitors.first().unwrap().clone();
    assert_eq!(v.status, "CANCELLED");
    assert_eq!(v.pin, None, "UniFi PIN must be detached on retire");

    // Reusing the freed PIN succeeds
    let (st2, _, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&cookie),
        None,
        Some(ORIGIN),
        Some(json!({ "label": "Reused", "kind": "ongoing", "pin": pin })),
    )
    .await;
    assert_eq!(st2, StatusCode::CREATED);
}

#[tokio::test]
async fn disabled_user_is_blocked_across_web_twilio_and_shortcut() {
    let (app, state, fake) = make_app().await;
    let home = create_household(&state.db, "Oak House", Some("oak")).unwrap();
    create_local_user(&state.db, "Admin", "admin", None, "adminpass123", "admin", Some(&home.id)).unwrap();
    let bob_id = create_local_user(&state.db, "Bob", "bob", None, "bobpass123", "resident", Some(&home.id)).unwrap();
    fake.state.lock().unwrap().users.push(FakeUser {
        id: "unifi-bob".into(),
        first_name: "Bob".into(),
        last_name: "Oak".into(),
        status: "ACTIVE".into(),
        pin: None,
        policies: vec![],
    });
    link_unifi_person_atomic(&state.db, "unifi-bob", &bob_id, &home.id, Some("+17075550199")).unwrap();

    let admin_cookie = sign_in(&app, "admin", "adminpass123").await;
    let bob_cookie = sign_in(&app, "bob", "bobpass123").await;

    // Create Bob's iPhone shortcut token
    let (st, sc, _) = req_json(&app, Method::POST, "/api/shortcuts", Some(&bob_cookie), None, Some(ORIGIN), None).await;
    assert_eq!(st, StatusCode::CREATED);
    let sc_token = sc["token"].as_str().unwrap().to_string();

    // Disable Bob via admin profile endpoint
    let (st, _, _) = req_json(
        &app,
        Method::PATCH,
        "/api/admin/people/unifi-bob/profile",
        Some(&admin_cookie),
        None,
        Some(ORIGIN),
        Some(json!({
            "name": "Bob",
            "email": null,
            "householdId": home.id,
            "disabled": true,
            "phones": [{ "phoneE164": "+17075550199", "label": "Mobile", "enabled": true, "canOpen": true, "canHoldOpen": false }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 1. Web session immediately rejected
    let (st, _, _) = req_json(&app, Method::GET, "/api/gate", Some(&bob_cookie), None, None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 2. Shortcut immediately rejected
    let (st, _, _) = req_json(&app, Method::POST, "/api/shortcuts/open", None, Some(&sc_token), None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 3. Twilio voice call immediately rejected (v1 bug fixed!)
    let (sig, form) = sign_twilio("/twilio/voice", &[("From", "+17075550199"), ("CallSid", "CA123")]);
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/twilio/voice")
                .header("content-type", "application/x-www-form-urlencoded")
                .header("x-twilio-signature", sig)
                .body(Body::from(form))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let xml = String::from_utf8(resp.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(xml.contains("not authorized"), "Disabled user must be blocked on Twilio: {xml}");
}

#[tokio::test]
async fn moving_household_keeps_shortcut_working_and_profile_edit_is_atomic() {
    let (app, state, fake) = make_app().await;
    let home_a = create_household(&state.db, "House A", Some("house-a")).unwrap();
    let home_b = create_household(&state.db, "House B", Some("house-b")).unwrap();
    create_local_user(&state.db, "Admin", "admin", None, "adminpass123", "admin", Some(&home_a.id)).unwrap();
    let carol_id = create_local_user(&state.db, "Carol", "carol", None, "carolpass123", "resident", Some(&home_a.id)).unwrap();
    let dave_id = create_local_user(&state.db, "Dave", "dave", None, "davepass123", "resident", Some(&home_b.id)).unwrap();
    fake.state.lock().unwrap().users.push(FakeUser {
        id: "unifi-carol".into(),
        first_name: "Carol".into(),
        last_name: "A".into(),
        status: "ACTIVE".into(),
        pin: None,
        policies: vec![],
    });
    link_unifi_person_atomic(&state.db, "unifi-carol", &carol_id, &home_a.id, None).unwrap();
    link_unifi_person_atomic(&state.db, "unifi-dave", &dave_id, &home_b.id, Some("+17075550111")).unwrap();

    let admin_cookie = sign_in(&app, "admin", "adminpass123").await;
    let carol_cookie = sign_in(&app, "carol", "carolpass123").await;

    let (_, sc, _) = req_json(&app, Method::POST, "/api/shortcuts", Some(&carol_cookie), None, Some(ORIGIN), None).await;
    let sc_token = sc["token"].as_str().unwrap().to_string();

    // Attempt profile update with duplicate phone -> must fail atomically WITHOUT changing name!
    let (st, _, _) = req_json(
        &app,
        Method::PATCH,
        "/api/admin/people/unifi-carol/profile",
        Some(&admin_cookie),
        None,
        Some(ORIGIN),
        Some(json!({
            "name": "Carol Should Roll Back",
            "email": null,
            "householdId": home_b.id,
            "phones": [{ "phoneE164": "+17075550111", "label": "Dup", "enabled": true, "canOpen": true, "canHoldOpen": false }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let stored_name: String = state.db.with(|c| c.query_row("SELECT name FROM users WHERE id = ?1", [&carol_id], |r| r.get(0))).unwrap();
    assert_eq!(stored_name, "Carol", "Failed phone write must roll back user name edit");

    // Now move Carol cleanly to House B -> her existing iPhone Shortcut MUST keep working!
    let (st, _, _) = req_json(
        &app,
        Method::PATCH,
        "/api/admin/people/unifi-carol/profile",
        Some(&admin_cookie),
        None,
        Some(ORIGIN),
        Some(json!({ "name": "Carol B", "email": null, "householdId": home_b.id, "phones": [] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, _) = req_json(&app, Method::POST, "/api/shortcuts/open", None, Some(&sc_token), None, None).await;
    assert_eq!(st, StatusCode::OK, "Shortcut must survive household reassignment");

    // Second immediate call must hit 30s cooldown (429)
    let (st, _, _) = req_json(&app, Method::POST, "/api/shortcuts/open", None, Some(&sc_token), None, None).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn unifi_pagination_over_100_users_and_drift_detection_and_pin_uniqueness() {
    let (app, state, fake) = make_app().await;
    let home = create_household(&state.db, "Hill House", Some("hill")).unwrap();
    let admin_id = create_local_user(&state.db, "Admin", "admin", None, "adminpass123", "admin", Some(&home.id)).unwrap();
    link_unifi_person_atomic(&state.db, "unifi-u-1", &admin_id, &home.id, None).unwrap();
    save_person_pin(&state.db, "unifi-u-1", "9876").unwrap();

    // Seed 125 UniFi users (>100 page size!)
    {
        let mut s = fake.state.lock().unwrap();
        for i in 1..=125 {
            s.users.push(FakeUser {
                id: format!("unifi-u-{i}"),
                first_name: "Person".into(),
                last_name: format!("{i:03}"),
                status: "ACTIVE".into(),
                pin: None,
                policies: vec![],
            });
        }
    }

    let admin_cookie = sign_in(&app, "admin", "adminpass123").await;
    let res = refresh_unifi_inventory(&state, true).await.unwrap();
    assert!(res.changed);

    let (st, ov, _) = req_json(&app, Method::GET, "/api/admin/overview", Some(&admin_cookie), None, None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ov["peopleCount"].as_u64(), Some(125), "All 125 paginated users must be loaded");

    // Trying to create a gate code with Admin's personal PIN (9876) must return 409 anti-enumeration!
    let (st, _, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&admin_cookie),
        None,
        Some(ORIGIN),
        Some(json!({ "label": "Conflict", "kind": "ongoing", "pin": "9876" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Create a valid home code, then delete its visitor directly in UniFi -> drift MUST appear!
    let (st, created, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&admin_cookie),
        None,
        Some(ORIGIN),
        Some(json!({ "label": "Home", "kind": "home", "pin": "5544" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let vid = created["code"]["unifiVisitorId"].as_str().unwrap().to_string();
    fake.state.lock().unwrap().visitors.retain(|v| v.id != vid);

    refresh_unifi_inventory(&state, true).await.unwrap();
    let (_, ov2, _) = req_json(&app, Method::GET, "/api/admin/overview", Some(&admin_cookie), None, None, None).await;
    let drift = ov2["drift"].as_array().unwrap();
    assert!(drift.iter().any(|d| d["kind"] == "gate_code"), "Missing UniFi visitor must be flagged as drift");
}

#[tokio::test]
async fn visitor_migration_rolls_back_and_restores_old_pin_on_unifi_failure() {
    let (app, state, fake) = make_app().await;
    let home = create_household(&state.db, "Pine House", Some("pine")).unwrap();
    create_local_user(&state.db, "Admin", "admin", None, "adminpass123", "admin", Some(&home.id)).unwrap();
    fake.state.lock().unwrap().visitors.push(FakeVisitor {
        id: "old-vis-1".into(),
        first_name: "Legacy".into(),
        last_name: "Gardener".into(),
        status: "VISITING".into(),
        start_time: 1_700_000_000,
        end_time: 1_900_000_000,
        pin: Some("7788".into()),
        week_schedule: None,
    });
    fake.state.lock().unwrap().fail_next_visitor_pin_assign = true;

    let admin_cookie = sign_in(&app, "admin", "adminpass123").await;
    let (st, _, _) = req_json(
        &app,
        Method::POST,
        "/api/admin/visitors/old-vis-1/migrate",
        Some(&admin_cookie),
        None,
        Some(ORIGIN),
        Some(json!({ "householdId": home.id, "label": "Gardener", "pin": "7788", "kind": "ongoing" })),
    )
    .await;
    assert_eq!(st, StatusCode::FAILED_DEPENDENCY);

    // Original visitor MUST still have its PIN restored!
    let s = fake.state.lock().unwrap();
    let old = s.visitors.iter().find(|v| v.id == "old-vis-1").unwrap();
    assert_eq!(old.pin.as_deref(), Some("7788"), "Failed migration must restore original UniFi PIN");
}

#[tokio::test]
async fn home_assistant_bearer_token_and_csrf_protection() {
    let (app, state, _fake) = make_app().await;
    let home = create_household(&state.db, "Cedar", Some("cedar")).unwrap();
    create_local_user(&state.db, "Admin", "admin", None, "adminpass123", "admin", Some(&home.id)).unwrap();
    let admin_cookie = sign_in(&app, "admin", "adminpass123").await;

    // Cookie mutation without Origin must be rejected (CSRF)
    let (st, _, _) = req_json(&app, Method::POST, "/api/gate", Some(&admin_cookie), None, None, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Create a Home Assistant token with gate:read + gate:open
    let (st, tok_resp, _) = req_json(
        &app,
        Method::POST,
        "/api/admin/tokens",
        Some(&admin_cookie),
        None,
        Some(ORIGIN),
        Some(json!({
            "name": "Home Assistant",
            "kind": "home_assistant",
            "scopes": ["gate:read", "gate:open"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let ha_secret = tok_resp["secret"].as_str().unwrap().to_string();

    // HA token can read & open the gate without Origin or cookies
    let (st, gate, _) = req_json(&app, Method::GET, "/api/gate", None, Some(&ha_secret), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(gate["state"], "closed");

    let (st, _, _) = req_json(&app, Method::POST, "/api/gate", None, Some(&ha_secret), None, None).await;
    assert_eq!(st, StatusCode::OK);

    // HA token MUST NOT access admin endpoints
    let (st, _, _) = req_json(&app, Method::GET, "/api/admin/overview", None, Some(&ha_secret), None, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn lossless_v1_migration_preserves_better_auth_scrypt_and_shortcuts() {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    {
        let src = rusqlite::Connection::open(tmp.path()).unwrap();
        src.execute_batch(
            "CREATE TABLE organization (id TEXT PRIMARY KEY, name TEXT, slug TEXT, created_at INTEGER);
             CREATE TABLE user (id TEXT PRIMARY KEY, name TEXT, email TEXT, username TEXT, role TEXT, banned INTEGER, created_at INTEGER, updated_at INTEGER);
             CREATE TABLE account (id TEXT PRIMARY KEY, user_id TEXT, provider_id TEXT, password TEXT);
             CREATE TABLE member (id TEXT PRIMARY KEY, organization_id TEXT, user_id TEXT, role TEXT, created_at INTEGER);
             CREATE TABLE unifi_person_links (controller_user_id TEXT PRIMARY KEY, user_id TEXT, linked_at TEXT);
             CREATE TABLE person_pins (controller_user_id TEXT PRIMARY KEY, household_id TEXT, label TEXT, pin TEXT, replaced_at TEXT);
             CREATE TABLE gate_codes (id TEXT PRIMARY KEY, household_id TEXT, label TEXT, pin TEXT, kind TEXT, starts_at TEXT, ends_at TEXT, controller_ends_at TEXT, controller_visitor_id TEXT, state TEXT, disabled_at TEXT, created_at TEXT, updated_at TEXT);
             CREATE TABLE shortcut_connections (id TEXT PRIMARY KEY, user_id TEXT, household_id TEXT, token_hash TEXT, created_at INTEGER, last_attempt_at INTEGER, last_used_at INTEGER);",
        )
        .unwrap();

        // Build a real Better Auth scrypt hash
        let salt = "abcdef0123456789abcdef0123456789";
        let params = scrypt::Params::new(14, 16, 1, 64).unwrap();
        let mut derived = [0u8; 64];
        scrypt::scrypt(b"OldPassword!99", salt.as_bytes(), &params, &mut derived).unwrap();
        let ba_hash = format!("{salt}:{}", hex::encode(derived));

        let raw_sc_tok = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"; // 43 chars
        let sc_hash = gatey::auth::session::hash_token(raw_sc_tok);

        src.execute(
            "INSERT INTO organization VALUES ('oren-home', 'Main House', 'main-house', 1700000000000)",
            [],
        ).unwrap();
        src.execute(
            "INSERT INTO user VALUES ('u1', 'Oren', 'oren@users.gatey.invalid', 'oren', 'admin', 0, 1700000000000, 1700000000000)",
            [],
        ).unwrap();
        src.execute(
            "INSERT INTO account VALUES ('a1', 'u1', 'credential', ?1)",
            [&ba_hash],
        ).unwrap();
        src.execute(
            "INSERT INTO member VALUES ('m1', 'oren-home', 'u1', 'owner', 1700000000000)",
            [],
        ).unwrap();
        src.execute(
            "INSERT INTO unifi_person_links VALUES ('unifi-oren', 'u1', '2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        src.execute(
            "INSERT INTO person_pins VALUES ('unifi-oren', 'oren-home', 'Oren', '2468', '2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        src.execute(
            "INSERT INTO shortcut_connections VALUES ('sc1', 'u1', 'oren-home', ?1, 1700000000000, NULL, NULL)",
            [&sc_hash],
        ).unwrap();
    }

    let (app, state, _fake) = make_app().await;
    let report = migrate_v1_database(tmp.path(), &state.db).unwrap();
    assert_eq!(report.households, 1);
    assert_eq!(report.users, 1);
    assert_eq!(report.shortcut_tokens, 1);

    // Fake @users.gatey.invalid email must be stripped to NULL
    let email: Option<String> = state.db.with(|c| c.query_row("SELECT email FROM users WHERE id = 'u1'", [], |r| r.get(0))).unwrap();
    assert_eq!(email, None);

    // Original Better Auth password works AND transparently upgrades to Argon2id!
    let _cookie = sign_in(&app, "oren", "OldPassword!99").await;
    let upgraded_hash: String = state.db.with(|c| c.query_row("SELECT password_hash FROM users WHERE id = 'u1'", [], |r| r.get(0))).unwrap();
    assert!(upgraded_hash.starts_with("$argon2id$"), "Login should upgrade legacy scrypt to Argon2id");

    // Existing iPhone Shortcut token works without re-pairing!
    let (st, _, _) = req_json(
        &app,
        Method::POST,
        "/api/shortcuts/open",
        None,
        Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn shared_codes_support_weekly_schedules_auto_pin_and_validation() {
    let (app, state, fake) = make_app().await;
    let home = create_household(&state.db, "Valley House", Some("valley")).unwrap();
    create_local_user(
        &state.db,
        "Oren",
        "oren",
        None,
        "password123",
        "resident",
        Some(&home.id),
    )
    .unwrap();
    let cookie = sign_in(&app, "oren", "password123").await;

    // 1. Ongoing code with weekday schedule and auto-generated PIN (kind omitted -> inferred ongoing)
    let (st, created, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&cookie),
        None,
        Some(ORIGIN),
        Some(json!({
            "label": "Gardeners",
            "schedule": {
                "days": ["fri", "mon", "tue", "wed", "thu", "mon"],
                "startTime": "08:00",
                "endTime": "17:00"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created["code"]["kind"], "ongoing");
    assert_eq!(created["code"]["endsAt"], Value::Null);
    assert_eq!(
        created["code"]["schedule"],
        json!({
            "days": ["mon", "tue", "wed", "thu", "fri"],
            "startTime": "08:00",
            "endTime": "17:00"
        })
    );
    let gardeners_id = created["code"]["id"].as_str().unwrap().to_string();

    // Verify UniFi received all 7 days with [] on weekends and 08:00:00-17:00:00 on weekdays
    {
        let visitors = &fake.state.lock().unwrap().visitors;
        let v = visitors.last().unwrap();
        let ws = v.week_schedule.as_ref().expect("week_schedule sent to UniFi");
        assert_eq!(ws["sunday"], json!([]));
        assert_eq!(ws["saturday"], json!([]));
        assert_eq!(
            ws["monday"],
            json!([{ "start_time": "08:00:00", "end_time": "17:00:00" }])
        );
        assert_eq!(
            ws["friday"],
            json!([{ "start_time": "08:00:00", "end_time": "17:00:00" }])
        );
    }

    // Reload via GET /api/gate-codes and confirm schedule round-trips intact
    let (st, listed, _) =
        req_json(&app, Method::GET, "/api/gate-codes", Some(&cookie), None, None, None).await;
    assert_eq!(st, StatusCode::OK);
    let item = listed["codes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == gardeners_id)
        .unwrap();
    assert_eq!(item["schedule"]["startTime"], "08:00");
    assert_eq!(item["schedule"]["endTime"], "17:00");

    // 2. Expiring code with schedule AND custom PIN (kind omitted -> inferred temporary)
    let ends = (Utc::now() + Duration::days(7)).to_rfc3339();
    let (st, temp, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&cookie),
        None,
        Some(ORIGIN),
        Some(json!({
            "label": "Roofers",
            "pin": "6420",
            "endsAt": ends,
            "schedule": {
                "days": ["mon", "wed", "fri"],
                "startTime": "07:30",
                "endTime": "16:00"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(temp["code"]["kind"], "temporary");
    assert_eq!(temp["code"]["pin"], "6420");
    assert!(temp["code"]["endsAt"].as_str().is_some());

    // 3. All 7 days 00:00-23:59 normalizes to null ("Any time")
    let (st, anytime, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&cookie),
        None,
        Some(ORIGIN),
        Some(json!({
            "label": "Delivery",
            "schedule": {
                "days": ["sun", "mon", "tue", "wed", "thu", "fri", "sat"],
                "startTime": "00:00",
                "endTime": "23:59"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(anytime["code"]["schedule"], Value::Null);

    // 4. Invalid schedules rejected cleanly (400)
    let (st, _, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&cookie),
        None,
        Some(ORIGIN),
        Some(json!({
            "label": "Bad Hours",
            "schedule": { "days": ["mon"], "startTime": "17:00", "endTime": "08:00" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&cookie),
        None,
        Some(ORIGIN),
        Some(json!({
            "label": "No Days",
            "schedule": { "days": [], "startTime": "08:00", "endTime": "17:00" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 5. Home code cannot have a schedule
    let (st, _, _) = req_json(
        &app,
        Method::POST,
        "/api/gate-codes",
        Some(&cookie),
        None,
        Some(ORIGIN),
        Some(json!({
            "label": "House",
            "kind": "home",
            "pin": "8326",
            "schedule": { "days": ["mon"], "startTime": "08:00", "endTime": "17:00" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}
