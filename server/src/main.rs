use std::path::PathBuf;

use clap::{Parser, Subcommand};
use rusqlite::OptionalExtension;
use tracing_subscriber::EnvFilter;

use gatey::api::build_router;
use gatey::auth::password::hash_password;
use gatey::auth::session::delete_other_sessions;
use gatey::config::Config;
use gatey::db::migrate_v1::migrate_v1_database;
use gatey::db::{now_iso, Db};
use gatey::domain::access_history::spawn_unifi_sync_loops;
use gatey::domain::events::spawn_gate_status_poller;
use gatey::domain::party_mode::{reconcile_party_mode, spawn_party_reconciler};
use gatey::domain::people::{create_household, create_local_user, list_households};
use gatey::domain::twilio::recover_pending_twilio_actions;
use gatey::AppState;

#[derive(Parser)]
#[command(name = "gatey", version, about = "Self-hosted UniFi Access residential gate controller")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the HTTP server and background reconcilers (default)
    Serve,
    /// Create the initial administrator (or reset their password if already present)
    CreateAdmin {
        #[arg(long)]
        username: Option<String>,
        #[arg(long)]
        email: Option<String>,
        #[arg(long)]
        name: Option<String>,
    },
    /// Reset password for any existing user by username
    ResetPassword { username: String },
    /// Losslessly import a v1 (Drizzle / Better Auth) gatey.sqlite database into the v2 DB
    MigrateV1 {
        /// Path to the v1 SQLite database file (opened read-only)
        source: PathBuf,
        /// Optional target v2 SQLite database path (defaults to GATEY_DB_PATH)
        #[arg(long)]
        target: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let cli = Cli::parse();
    let config = Config::from_env()?;

    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => run_serve(config).await,
        Command::CreateAdmin {
            username,
            email,
            name,
        } => run_create_admin(&config, username, email, name),
        Command::ResetPassword { username } => run_reset_password(&config, &username),
        Command::MigrateV1 { source, target } => {
            let dest = target.unwrap_or_else(|| config.db_path.clone());
            let db = Db::open(&dest)?;
            let report = migrate_v1_database(&source, &db)?;
            println!(
                "Migrated v1 database into {}:\n  households: {}\n  users: {}\n  gate_codes: {}\n  phone_numbers: {}\n  shortcut_tokens: {}\n  access_events: {}\n  actor_links: {}\n  service_accounts: {}\n  audit_rows: {}\n  twilio_attempts: {}\n  party_mode: {}",
                dest.display(),
                report.households,
                report.users,
                report.gate_codes,
                report.phone_numbers,
                report.shortcut_tokens,
                report.access_events,
                report.actor_links,
                report.service_accounts,
                report.audit_rows,
                report.twilio_attempts,
                report.party_mode,
            );
            Ok(())
        }
    }
}

async fn run_serve(config: Config) -> anyhow::Result<()> {
    let bind_addr = config.bind_addr;
    let db = Db::open(&config.db_path)?;
    let state = AppState::new(config, db)?;

    // Startup recovery: mark any in-flight Twilio actions cut off by restart as unknown.
    let recovered = recover_pending_twilio_actions(&state.db);
    if recovered > 0 {
        tracing::warn!(recovered, "Marked interrupted Twilio actions as unknown");
    }

    // Reconcile party mode on boot, then start native in-process background loops.
    if let Err(err) = reconcile_party_mode(&state).await {
        tracing::warn!(error = %err, "Startup party-mode reconciliation failed");
    }
    spawn_party_reconciler(state.clone());
    spawn_unifi_sync_loops(state.clone());
    spawn_gate_status_poller(state.clone());
    state.cameras.spawn_workers(state.shutdown_rx());

    let shutdown_state = state.clone();
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    tracing::info!(addr = %bind_addr, "Gatey v2 listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            shutdown_state.trigger_shutdown();
        })
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        let _ = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("install SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    tracing::info!("Shutdown signal received, draining connections");
}

fn prompt_confirmed_password() -> anyhow::Result<String> {
    loop {
        let pw = rpassword::prompt_password("Password (min 8 chars): ")?;
        let confirm = rpassword::prompt_password("Confirm password: ")?;
        if pw != confirm {
            eprintln!("Passwords did not match. Try again.");
            continue;
        }
        if pw.len() < 8 {
            eprintln!("Password must be at least 8 characters. Try again.");
            continue;
        }
        return Ok(pw);
    }
}

fn run_create_admin(
    config: &Config,
    username_arg: Option<String>,
    email_arg: Option<String>,
    name_arg: Option<String>,
) -> anyhow::Result<()> {
    let username = username_arg
        .or_else(|| config.admin_username.clone())
        .ok_or_else(|| anyhow::anyhow!("Pass --username or set GATEY_ADMIN_USERNAME."))?
        .trim()
        .to_ascii_lowercase();
    let email = email_arg
        .or_else(|| config.admin_email.clone())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let name = name_arg
        .or_else(|| config.admin_name.clone())
        .unwrap_or_else(|| username.clone());

    let db = Db::open(&config.db_path)?;
    let existing: Option<String> = db.with(|conn| {
        conn.query_row(
            "SELECT id FROM users WHERE lower(username) = ?1",
            [&username],
            |r| r.get(0),
        )
        .optional()
    })?;

    let pw = prompt_confirmed_password()?;
    if let Some(uid) = existing {
        let hash = hash_password(&pw)?;
        db.with(|conn| {
            conn.execute(
                "UPDATE users SET password_hash = ?1, role = 'admin', disabled_at = NULL, updated_at = ?2 WHERE id = ?3",
                rusqlite::params![hash, now_iso(), uid],
            )
        })?;
        delete_other_sessions(&db, &uid, None)?;
        println!("Reset administrator password for '{username}' and revoked existing sessions.");
        return Ok(());
    }

    // Ensure at least one household exists so the admin can use the resident UI too.
    let household_id = match list_households(&db)?.into_iter().next() {
        Some(h) => h.id,
        None => create_household(&db, "Home", Some("home"))?.id,
    };

    create_local_user(
        &db,
        &name,
        &username,
        email.as_deref(),
        &pw,
        "admin",
        Some(&household_id),
    )?;
    println!("Administrator '{username}' created.");
    Ok(())
}

fn run_reset_password(config: &Config, username: &str) -> anyhow::Result<()> {
    let db = Db::open(&config.db_path)?;
    let uid: Option<String> = db.with(|conn| {
        conn.query_row(
            "SELECT id FROM users WHERE lower(username) = ?1",
            [username.trim().to_ascii_lowercase()],
            |r| r.get(0),
        )
        .optional()
    })?;
    let Some(uid) = uid else {
        anyhow::bail!("No user found with username '{username}'.");
    };
    let pw = prompt_confirmed_password()?;
    let hash = hash_password(&pw)?;
    db.with(|conn| {
        conn.execute(
            "UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![hash, now_iso(), uid],
        )
    })?;
    delete_other_sessions(&db, &uid, None)?;
    println!("Password updated for '{username}'.");
    Ok(())
}
