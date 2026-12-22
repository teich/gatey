-- Gatey v2 Clean Schema (STRICT tables, foreign keys enforced)

CREATE TABLE households (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  slug TEXT NOT NULL UNIQUE,
  is_protected INTEGER NOT NULL DEFAULT 0 CHECK (is_protected IN (0, 1)),
  created_at TEXT NOT NULL
) STRICT;

CREATE TABLE users (
  id TEXT PRIMARY KEY,
  household_id TEXT REFERENCES households(id) ON DELETE RESTRICT,
  username TEXT NOT NULL COLLATE NOCASE UNIQUE,
  name TEXT NOT NULL,
  email TEXT COLLATE NOCASE UNIQUE,
  password_hash TEXT NOT NULL,
  role TEXT NOT NULL DEFAULT 'resident' CHECK (role IN ('resident', 'admin')),
  unifi_user_id TEXT UNIQUE,
  personal_pin TEXT,
  disabled_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
) STRICT;

CREATE INDEX users_household_idx ON users(household_id);

CREATE TABLE sessions (
  token_hash TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  user_agent TEXT
) STRICT;

CREATE INDEX sessions_user_idx ON sessions(user_id);
CREATE INDEX sessions_expires_idx ON sessions(expires_at);

CREATE TABLE gate_codes (
  id TEXT PRIMARY KEY,
  household_id TEXT NOT NULL REFERENCES households(id) ON DELETE RESTRICT,
  kind TEXT NOT NULL CHECK (kind IN ('home', 'ongoing', 'temporary')),
  label TEXT NOT NULL,
  pin TEXT NOT NULL,
  starts_at TEXT NOT NULL,
  ends_at TEXT,
  controller_ends_at TEXT NOT NULL,
  unifi_visitor_id TEXT NOT NULL UNIQUE,
  disabled_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
) STRICT;

CREATE UNIQUE INDEX gate_codes_active_home_household_uidx
  ON gate_codes(household_id)
  WHERE kind = 'home' AND disabled_at IS NULL;

CREATE INDEX gate_codes_household_idx ON gate_codes(household_id, kind, disabled_at);
CREATE INDEX gate_codes_active_pin_idx ON gate_codes(pin) WHERE disabled_at IS NULL;

CREATE TABLE phone_numbers (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  phone_e164 TEXT NOT NULL UNIQUE,
  label TEXT NOT NULL DEFAULT 'Mobile',
  notes TEXT NOT NULL DEFAULT '',
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  can_open INTEGER NOT NULL DEFAULT 1 CHECK (can_open IN (0, 1)),
  can_hold_open INTEGER NOT NULL DEFAULT 0 CHECK (can_hold_open IN (0, 1)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
) STRICT;

CREATE INDEX phone_numbers_user_idx ON phone_numbers(user_id);

-- Unified Bearer tokens for Shortcuts, future native iOS app, and Home Assistant.
CREATE TABLE api_tokens (
  id TEXT PRIMARY KEY,
  user_id TEXT REFERENCES users(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('shortcut', 'mobile_app', 'home_assistant', 'api')),
  scopes TEXT NOT NULL,
  token_hash TEXT NOT NULL UNIQUE,
  cooldown_secs INTEGER NOT NULL DEFAULT 0,
  last_attempt_at INTEGER,
  last_used_at INTEGER,
  revoked_at TEXT,
  created_at TEXT NOT NULL
) STRICT;

CREATE INDEX api_tokens_user_kind_idx ON api_tokens(user_id, kind);

CREATE TABLE party_mode (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  state TEXT NOT NULL CHECK (state IN ('scheduled', 'starting', 'active', 'ending', 'failed', 'ended', 'cancelled')),
  starts_at TEXT NOT NULL,
  ends_at TEXT NOT NULL,
  household_id TEXT NOT NULL REFERENCES households(id) ON DELETE RESTRICT,
  household_name TEXT NOT NULL,
  actor_user_id TEXT NOT NULL,
  actor_name TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE unifi_access_events (
  id TEXT PRIMARY KEY,
  occurred_at TEXT NOT NULL,
  actor_controller_id TEXT,
  actor_type TEXT NOT NULL DEFAULT '',
  actor_display_name TEXT NOT NULL DEFAULT '',
  credential_provider TEXT NOT NULL DEFAULT '',
  event_type TEXT NOT NULL,
  result TEXT NOT NULL DEFAULT '',
  display_message TEXT NOT NULL DEFAULT '',
  reason TEXT NOT NULL DEFAULT '',
  door_id TEXT NOT NULL,
  door_name TEXT NOT NULL DEFAULT '',
  activity_resource_id TEXT,
  received_at TEXT NOT NULL
) STRICT;

CREATE INDEX unifi_access_events_occurred_idx ON unifi_access_events(occurred_at);
CREATE INDEX unifi_access_events_actor_occurred_idx ON unifi_access_events(actor_controller_id, occurred_at);
CREATE INDEX unifi_access_events_result_occurred_idx ON unifi_access_events(result, occurred_at);

CREATE TABLE unifi_actor_links (
  controller_actor_id TEXT PRIMARY KEY,
  actor_type TEXT NOT NULL,
  subject_type TEXT NOT NULL CHECK (subject_type IN ('gate_code', 'credential', 'person', 'visitor')),
  subject_id TEXT NOT NULL,
  household_id TEXT REFERENCES households(id) ON DELETE RESTRICT,
  label TEXT NOT NULL DEFAULT '',
  role TEXT NOT NULL DEFAULT 'current' CHECK (role IN ('current', 'legacy', 'assigned')),
  linked_at TEXT NOT NULL,
  retired_at TEXT
) STRICT;

CREATE INDEX unifi_actor_links_subject_idx ON unifi_actor_links(subject_type, subject_id);
CREATE INDEX unifi_actor_links_household_idx ON unifi_actor_links(household_id);

CREATE TABLE unifi_service_accounts (
  controller_user_id TEXT PRIMARY KEY,
  label TEXT NOT NULL,
  marked_at TEXT NOT NULL,
  marked_by_user_id TEXT NOT NULL,
  marked_by_name TEXT NOT NULL
) STRICT;

CREATE TABLE unifi_sync_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  access_state TEXT NOT NULL DEFAULT 'idle' CHECK (access_state IN ('idle', 'running', 'succeeded', 'failed')),
  coverage_starts_at TEXT,
  complete_through TEXT,
  access_last_started_at TEXT,
  access_last_succeeded_at TEXT,
  access_last_error TEXT NOT NULL DEFAULT '',
  inventory_users_json TEXT NOT NULL DEFAULT '[]',
  inventory_visitors_json TEXT NOT NULL DEFAULT '[]',
  inventory_version INTEGER NOT NULL DEFAULT 0,
  inventory_last_attempted_at TEXT,
  inventory_last_succeeded_at TEXT,
  inventory_last_changed_at TEXT,
  inventory_last_error TEXT NOT NULL DEFAULT '',
  updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE audit_log (
  id TEXT PRIMARY KEY,
  occurred_at TEXT NOT NULL,
  category TEXT NOT NULL DEFAULT 'audit' CHECK (category IN ('audit', 'twilio')),
  actor_user_id TEXT,
  actor_name TEXT NOT NULL DEFAULT '',
  household_id TEXT,
  household_name TEXT,
  action TEXT NOT NULL,
  outcome TEXT NOT NULL CHECK (outcome IN ('succeeded', 'failed', 'info')),
  call_sid TEXT NOT NULL DEFAULT '',
  caller_e164 TEXT NOT NULL DEFAULT '',
  detail TEXT NOT NULL DEFAULT '',
  details_json TEXT NOT NULL DEFAULT '{}'
) STRICT;

CREATE INDEX audit_log_occurred_idx ON audit_log(category, occurred_at);
CREATE INDEX audit_log_call_idx ON audit_log(call_sid, occurred_at) WHERE call_sid != '';

CREATE TABLE twilio_call_actions (
  id TEXT PRIMARY KEY,
  call_sid TEXT NOT NULL,
  action TEXT NOT NULL CHECK (action IN ('open', 'hold_open')),
  caller_e164 TEXT NOT NULL,
  actor_user_id TEXT NOT NULL,
  actor_name TEXT NOT NULL,
  household_id TEXT NOT NULL,
  household_name TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('pending', 'succeeded', 'failed', 'unknown')),
  requested_at TEXT NOT NULL,
  completed_at TEXT,
  detail TEXT NOT NULL DEFAULT '',
  UNIQUE(call_sid, action)
) STRICT;

CREATE INDEX twilio_call_actions_requested_idx ON twilio_call_actions(requested_at);
