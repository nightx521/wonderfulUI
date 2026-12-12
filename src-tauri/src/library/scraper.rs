//! Source adapters that scrape read-only inputs into the local library.

use crate::library::aclos_identity::AclosIdentityIndex;
use crate::library::events::normalize_match_events;
use crate::library::{now_ms, sha256_hex};
use crate::parser;
use crate::parser::model::{MatchRecord, SnapshotAchievement};
use crate::parser::reader::SnapshotData;
use crate::parser::settlement::{merge_settlements, Settlement};
use rayon::prelude::*;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tauri::Emitter;
use uuid::Uuid;

/// Serialize scrapes so startup background scan and manual full/incremental
/// scrapes never interleave SQLite writes.
pub(super) static SCRAPE_LOCK: Mutex<()> = Mutex::new(());

const ACLOS_SOURCE_ID: &str = "aclos_wonderfuldb";

#[derive(Debug, Clone, Default)]
pub struct ScrapeSummary {
    pub matches_seen: usize,
    pub videos_seen: usize,
    pub events_seen: usize,
    pub errors_seen: usize,
    pub skipped_accounts: usize,
    /// Sum of account-file sizes processed so far (parsed + skipped + empty + error).
    /// Must reach `size_bytes_total` when the scrape finishes so progress UIs hit 100%.
    pub size_bytes_done: i64,
    /// Sum of all account-file sizes discovered at the start of the scrape.
    pub size_bytes_total: i64,
}

#[derive(Clone, serde::Serialize)]
struct ScrapePhaseEvent {
    phase: String,
    label: String,
    sub: Option<String>,
}

#[derive(Clone, serde::Serialize)]
struct AccountStartedEvent {
    openid: String,
    current: usize,
    total: usize,
    size_bytes_done: i64,
    size_bytes_total: i64,
}

#[derive(Clone, serde::Serialize)]
struct AccountFinishedEvent {
    openid: String,
    status: String,
    current: usize,
    total: usize,
    size_bytes_done: i64,
    size_bytes_total: i64,
    error: Option<String>,
}

#[derive(Clone, serde::Serialize)]
struct AccountLoadedEvent {
    openid: String,
    matches_count: usize,
    videos_count: usize,
    events_count: usize,
    status: String, // "ok" | "error"
    error: Option<String>,
    duration_ms: i64,
    current: usize,
    total: usize,
}

#[derive(Clone, serde::Serialize)]
struct ScrapeSummaryEventData {
    matches_seen: usize,
    videos_seen: usize,
    events_seen: usize,
    errors_seen: usize,
    skipped_accounts: usize,
    duration_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrapeMode {
    Incremental,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SourceFileMeta {
    size_bytes: i64,
    mtime_ms: Option<i64>,
}

fn metadata_mtime_ms(meta: &std::fs::Metadata) -> Option<i64> {
    let modified = meta.modified().ok()?;
    let duration = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(duration.as_millis() as i64)
}

fn source_file_meta(path: &Path) -> Option<SourceFileMeta> {
    let meta = std::fs::metadata(path).ok()?;
    Some(SourceFileMeta {
        size_bytes: meta.len() as i64,
        mtime_ms: metadata_mtime_ms(&meta),
    })
}

fn progress_after_file(current: i64, source_meta: Option<SourceFileMeta>) -> i64 {
    current.saturating_add(source_meta.map_or(0, |meta| meta.size_bytes))
}

fn snapshot_file_meta(dir: &Path, openid: &str) -> Option<SourceFileMeta> {
    source_file_meta(&dir.join(format!("snapshot{}", openid)))
}

struct AccountSnapshot {
    nick: Option<String>,
    tag: Option<String>,
    former_names: Option<Vec<String>>,
    data: SnapshotData,
    valid: bool,
    retry: bool,
}

fn read_snapshot_for_account(
    dir: &Path,
    openid: &str,
    identity: &AclosIdentityIndex,
    log_errors: bool,
) -> AccountSnapshot {
    let snapshot_path = dir.join(format!("snapshot{}", openid));
    let result = parser::reader::parse_snapshot_db_checked(&snapshot_path, openid);
    let (mut data, valid, retry) = match result {
        Ok(data) => (data, true, false),
        Err(error) => {
            let retry = error.code() != "file_missing";
            if log_errors && retry {
                crate::app_log::write(
                    crate::app_log::LogLevel::Warn,
                    "snapshot-read",
                    format!(
                        "account={openid}; code={}; retaining prior metadata; {error}",
                        error.code()
                    ),
                );
            }
            (SnapshotData::default(), false, retry)
        }
    };
    let former_names = data.nick.as_ref().map(|_| std::mem::take(&mut data.former_names));
    let (nick, tag) = identity.merge_with_snapshot(openid, data.nick.take(), data.tag.take());
    AccountSnapshot {
        nick,
        tag,
        former_names,
        data,
        valid,
        retry,
    }
}

fn upsert_source(conn: &Connection, dir: &Path, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sources(id, kind, root_path, enabled, created_at, updated_at)
         VALUES(?1, 'aclos_wonderfuldb', ?2, 1, ?3, ?3)
         ON CONFLICT(id) DO UPDATE SET
           root_path = excluded.root_path,
           updated_at = excluded.updated_at",
        params![ACLOS_SOURCE_ID, dir.to_string_lossy(), now],
    )?;
    Ok(())
}

/// Remove an account that has no highlight matches from the library.
/// Keeps `account_preferences` (rename/order) so a later reappearance restores prefs.
fn purge_empty_account(conn: &Connection, openid: &str) -> rusqlite::Result<()> {
    // events/videos hang off matches; delete by match openid via subqueries.
    conn.execute(
        "DELETE FROM events WHERE match_id IN (SELECT id FROM matches WHERE openid = ?1)",
        params![openid],
    )?;
    conn.execute(
        "DELETE FROM videos WHERE match_id IN (SELECT id FROM matches WHERE openid = ?1)",
        params![openid],
    )?;
    conn.execute("DELETE FROM matches WHERE openid = ?1", params![openid])?;
    conn.execute(
        "DELETE FROM snapshot_achievements WHERE openid = ?1",
        params![openid],
    )?;
    conn.execute("DELETE FROM accounts WHERE openid = ?1", params![openid])?;
    Ok(())
}

/// Remove matches no longer present in the latest successful payload for an
/// account. Parse failures intentionally skip this path so the last known-good
/// library remains available.
fn purge_stale_matches(
    conn: &Connection,
    openid: &str,
    current_ids: &HashSet<&str>,
) -> rusqlite::Result<usize> {
    let mut stmt = conn.prepare("SELECT id FROM matches WHERE openid = ?1")?;
    let existing = stmt
        .query_map(params![openid], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);

    let stale: Vec<String> = existing
        .into_iter()
        .filter(|id| !current_ids.contains(id.as_str()))
        .collect();
    for match_id in &stale {
        conn.execute("DELETE FROM events WHERE match_id = ?1", params![match_id])?;
        conn.execute("DELETE FROM videos WHERE match_id = ?1", params![match_id])?;
        conn.execute("DELETE FROM matches WHERE id = ?1", params![match_id])?;
    }
    Ok(stale.len())
}

fn mark_scrape_job_failed(conn: &Connection, job_id: &str, message: &str) {
    let _ = conn.execute(
        "UPDATE scrape_jobs
         SET finished_at = ?1, status = 'failed', message = ?2
         WHERE id = ?3",
        params![now_ms(), message, job_id],
    );
}

/// Update nick/tag only (incremental skip path). LevelDB identity preferred
/// fields overwrite when provided; leaves achievements and match rows alone.
fn refresh_account_identity(
    conn: &Connection,
    openid: &str,
    nick: Option<&str>,
    tag: Option<&str>,
    now: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE accounts SET
           nick = ?2,
           tag = ?3,
           last_seen_at = ?4
         WHERE openid = ?1 AND former_names_json IS NULL",
        params![openid, nick, tag, now],
    )?;
    Ok(())
}

fn account_name_history_json(
    conn: &Connection,
    openid: &str,
    nick: &str,
    tag: Option<&str>,
    snapshot_names: &[String],
) -> rusqlite::Result<String> {
    let label = |name: &str, tag: Option<&str>| {
        tag.map_or_else(|| name.to_owned(), |tag| format!("{name}#{tag}"))
    };
    let current = label(nick, tag);
    let previous = conn.query_row(
        "SELECT nick, tag, former_names_json FROM accounts
         WHERE openid = ?1 AND former_names_json IS NOT NULL",
        [openid],
        |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?,
                  row.get::<_, String>(2)?)),
    ).optional()?;
    let mut names = snapshot_names.to_vec();
    if let Some((previous_nick, previous_tag, history)) = previous {
        if let Some(previous_nick) = previous_nick {
            if previous_nick != nick || (tag.is_some() && previous_tag.is_some()) {
                names.insert(0, label(&previous_nick, previous_tag.as_deref()));
            }
        }
        names.extend(serde_json::from_str::<Vec<String>>(&history).unwrap_or_default());
    }
    let mut seen = HashSet::new();
    names.retain(|name| name != &current && seen.insert(name.clone()));
    Ok(serde_json::to_string(&names).expect("names are serializable"))
}

fn upsert_account(
    conn: &Connection,
    openid: &str,
    path: &Path,
    source_meta: Option<SourceFileMeta>,
    snapshot_meta: Option<SourceFileMeta>,
    nick: Option<String>,
    tag: Option<String>,
    former_names: Option<&[String]>,
    achievements: &[SnapshotAchievement],
    match_details: &[crate::parser::model::SnapshotMatchDetail],
    snapshot_valid: bool,
    settlements_json: Option<&str>,
    parse_error: Option<&str>,
    parse_error_code: Option<&str>,
    now: i64,
) -> rusqlite::Result<()> {
    let former_names_json = former_names.zip(nick.as_deref())
        .map(|(names, nick)| account_name_history_json(conn, openid, nick, tag.as_deref(), names))
        .transpose()?;
    conn.execute(
        "INSERT INTO accounts(
            openid, nick, tag, parse_error, source_id, source_path,
            source_size_bytes, source_mtime_ms, snapshot_size_bytes, snapshot_mtime_ms,
            last_seen_at, parse_error_code, match_details_json, former_names_json, settlements_json
         )
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?15, ?16)
         ON CONFLICT(openid) DO UPDATE SET
           nick = CASE WHEN excluded.former_names_json IS NOT NULL
                            OR (accounts.former_names_json IS NULL AND excluded.nick IS NOT NULL)
                       THEN excluded.nick ELSE accounts.nick END,
           tag = CASE WHEN excluded.former_names_json IS NOT NULL
                           OR (accounts.former_names_json IS NULL AND excluded.nick IS NOT NULL)
                      THEN excluded.tag ELSE accounts.tag END,
           former_names_json = COALESCE(excluded.former_names_json, accounts.former_names_json),
           settlements_json = COALESCE(excluded.settlements_json, accounts.settlements_json),
           parse_error = excluded.parse_error,
           parse_error_code = excluded.parse_error_code,
           match_details_json = CASE WHEN ?14 THEN excluded.match_details_json ELSE accounts.match_details_json END,
           source_id = excluded.source_id,
           source_path = excluded.source_path,
           source_size_bytes = excluded.source_size_bytes,
           source_mtime_ms = excluded.source_mtime_ms,
           snapshot_size_bytes = excluded.snapshot_size_bytes,
           snapshot_mtime_ms = excluded.snapshot_mtime_ms,
           last_seen_at = excluded.last_seen_at",
        params![
            openid,
            nick,
            tag,
            parse_error,
            ACLOS_SOURCE_ID,
            path.to_string_lossy(),
            source_meta.map(|m| m.size_bytes),
            source_meta.and_then(|m| m.mtime_ms),
            snapshot_meta.map(|m| m.size_bytes),
            snapshot_meta.and_then(|m| m.mtime_ms),
            now,
            parse_error_code,
            serde_json::to_string(match_details).unwrap_or_else(|_| "[]".into()),
            snapshot_valid,
            former_names_json,
            settlements_json,
        ],
    )?;
    if !snapshot_valid {
        return Ok(());
    }
    conn.execute(
        "DELETE FROM snapshot_achievements WHERE openid = ?1 AND source_id = ?2",
        params![openid, ACLOS_SOURCE_ID],
    )?;
    for a in achievements {
        conn.execute(
            "INSERT INTO snapshot_achievements(
                openid, matches_id, achv_type, type_str, source_id, last_seen_at
             )
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(openid, matches_id) DO UPDATE SET
               achv_type = excluded.achv_type,
               type_str = excluded.type_str,
               source_id = excluded.source_id,
               last_seen_at = excluded.last_seen_at",
            params![
                openid,
                a.matches_id,
                a.achv_type,
                a.type_str,
                ACLOS_SOURCE_ID,
                now
            ],
        )?;
    }
    Ok(())
}

fn upsert_match(conn: &Connection, m: &MatchRecord, now: i64) -> rusqlite::Result<()> {
    let stats_json = serde_json::to_string(&m.stats).unwrap_or_else(|_| "{}".to_string());
    let career_json = m
        .extras
        .get("career")
        .and_then(|v| serde_json::to_string(v).ok());
    let raw_json = serde_json::to_string(m).unwrap_or_else(|_| "{}".to_string());
    let raw_hash = sha256_hex(&raw_json);
    conn.execute(
        "INSERT INTO matches(
            id, source_id, source_match_id, openid, matches_time, game_start_time,
            game_end_time, map_id, map_name, agent_id, agent_name, mode, mode_name,
            stats_json, career_json, raw_json, raw_hash, last_seen_at
         )
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
         ON CONFLICT(source_id, source_match_id) DO UPDATE SET
            openid = excluded.openid,
            matches_time = excluded.matches_time,
            game_start_time = excluded.game_start_time,
            game_end_time = excluded.game_end_time,
            map_id = excluded.map_id,
            map_name = excluded.map_name,
            agent_id = excluded.agent_id,
            agent_name = excluded.agent_name,
            mode = excluded.mode,
            mode_name = excluded.mode_name,
            stats_json = excluded.stats_json,
            career_json = excluded.career_json,
            raw_json = excluded.raw_json,
            raw_hash = excluded.raw_hash,
            last_seen_at = excluded.last_seen_at",
        params![
            m.matches_id,
            ACLOS_SOURCE_ID,
            m.matches_id,
            m.open_id,
            m.matches_time,
            m.game_start_time,
            m.game_end_time,
            m.map.map_id,
            m.map.map_name,
            m.agent.agent_id,
            m.agent.agent_name,
            m.mode,
            m.stats.mode_name,
            stats_json,
            career_json,
            raw_json,
            raw_hash,
            now,
        ],
    )?;
    Ok(())
}

fn partial_records_is_cacheable(parse_error: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(parse_error) else {
        return false;
    };
    let has_records = value
        .get("records")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|records| !records.is_empty());
    let conflicts = value
        .get("conflicting_records")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    has_records && conflicts == 0
}

fn read_cached_settlements(
    conn: &Connection,
    openid: &str,
) -> rusqlite::Result<BTreeMap<String, Settlement>> {
    let json: Option<String> = conn
        .query_row(
            "SELECT settlements_json FROM accounts WHERE openid = ?1",
            [openid],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(json
        .as_deref()
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or_default())
}

fn account_is_fresh(
    conn: &Connection,
    openid: &str,
    source_meta: SourceFileMeta,
    snapshot_meta: Option<SourceFileMeta>,
) -> rusqlite::Result<bool> {
    let stored = conn
        .query_row(
            "SELECT
                parse_error,
                parse_error_code,
                source_size_bytes,
                source_mtime_ms,
                snapshot_size_bytes,
                snapshot_mtime_ms,
                match_details_json IS NOT NULL AND settlements_json IS NOT NULL
             FROM accounts
             WHERE openid = ?1 AND source_id = ?2",
            params![openid, ACLOS_SOURCE_ID],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, bool>(6)?,
                ))
            },
        )
        .optional()?;

    let Some((
        parse_error,
        parse_error_code,
        source_size,
        source_mtime,
        snapshot_size,
        snapshot_mtime,
        metadata_scanned,
    )) = stored
    else {
        return Ok(false);
    };
    let error_blocks_skip = parse_error.as_deref().is_some_and(|e| {
        !e.is_empty()
            && !(parse_error_code.as_deref() == Some("partial_records")
                && partial_records_is_cacheable(e))
    });
    if !metadata_scanned || error_blocks_skip {
        return Ok(false);
    }

    Ok(source_size == Some(source_meta.size_bytes)
        && source_mtime == source_meta.mtime_ms
        && snapshot_size == snapshot_meta.map(|m| m.size_bytes)
        && snapshot_mtime == snapshot_meta.and_then(|m| m.mtime_ms))
}

fn file_mtime_ms(path: &str) -> Option<i64> {
    let meta = std::fs::metadata(path).ok()?;
    metadata_mtime_ms(&meta)
}

/// Quarantine incomplete/conflicting records before writing. Do not reject other
/// matches in the account or let source order choose a conflicting video's owner.
#[derive(Default, serde::Serialize)]
struct RecordValidation {
    skipped_records: usize,
    training_records: usize,
    missing_match_ids: usize,
    duplicate_match_ids: usize,
    conflicting_records: usize,
    records: Vec<serde_json::Value>,
}

fn validate_account_records(
    conn: &Connection,
    openid: &str,
    matches: &mut Vec<MatchRecord>,
) -> rusqlite::Result<RecordValidation> {
    let mut match_ids = HashMap::<String, usize>::new();
    let mut videos: HashMap<String, (String, String)> = HashMap::new();
    let mut conflicting_videos = HashSet::new();
    for m in matches.iter() {
        *match_ids.entry(m.matches_id.clone()).or_default() += 1;
        // Missing identities are not real matches and cannot claim video IDs.
        if m.matches_id.trim().is_empty() {
            continue;
        }
        for video in &m.videos {
            let raw = serde_json::to_string(video).expect("video model is serializable");
            if let Some((owner, previous)) = videos.get(&video.video_id) {
                if owner != &m.matches_id || previous != &raw {
                    conflicting_videos.insert(video.video_id.clone());
                }
            } else {
                videos.insert(video.video_id.clone(), (m.matches_id.clone(), raw));
            }
        }
    }
    let mut report = RecordValidation::default();
    let mut accepted = Vec::new();
    for mut m in std::mem::take(matches) {
        // Only rejected records need a warning fingerprint; accepted matches
        // already have their own normal indexing/hash path.
        let fingerprint=||sha256_hex(&serde_json::to_string(&m).expect("match model is serializable"));
        if m.matches_id.trim().is_empty() {
            let is_training = !m.videos.is_empty()
                && m.videos.iter().all(|video| video.video_type.trim() == "战技测试");
            let reason = if m.videos.is_empty() {
                "no_highlight_records"
            } else if is_training {
                report.training_records += 1;
                "training_records"
            } else {
                report.missing_match_ids += 1;
                "missing_match_ids"
            };
            report.skipped_records += 1;
            report.records.push(serde_json::json!({"fingerprint":fingerprint(),"reason":reason}));
            continue;
        }
        if match_ids[&m.matches_id] > 1 {
            report.duplicate_match_ids += 1;
            report.skipped_records += 1;
            report.records.push(serde_json::json!({"fingerprint":fingerprint(),"reason":"duplicate_match_ids"}));
            continue;
        }
        let previous_account: Option<String> = conn
            .query_row(
                "SELECT openid FROM matches WHERE id = ?1",
                [&m.matches_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        let mut conflict = (!m.open_id.is_empty() && m.open_id != openid)
            || previous_account.is_some_and(|owner| !owner.is_empty() && owner != openid);
        for video in &m.videos {
            let previous_owner: Option<String> = conn
                .query_row(
                    "SELECT match_id FROM videos WHERE id = ?1",
                    [&video.video_id],
                    |row| row.get(0),
                )
                .optional()?;
            conflict |= video.video_id.trim().is_empty()
                || conflicting_videos.contains(&video.video_id)
                || previous_owner.is_some_and(|owner| owner != m.matches_id);
        }
        if conflict {
            report.conflicting_records += 1;
            report.skipped_records += 1;
            report.records.push(serde_json::json!({"fingerprint":fingerprint(),"reason":"conflicting_records"}));
            continue;
        }
        // The numeric source filename is the account identity even when a
        // partial ACLOS match omits openID. Never replace an explicit other owner.
        m.open_id = openid.to_string();
        let mut seen = HashSet::new();
        m.videos.retain(|v| seen.insert(v.video_id.clone()));
        accepted.push(m);
    }
    *matches = accepted;
    Ok(report)
}

fn upsert_videos(conn: &Connection, m: &MatchRecord, now: i64) -> rusqlite::Result<usize> {
    // Replace the match video set (same pattern as events): drop stale rows first
    // so stats/`videos` no longer retain highlights ACLOS removed from the match.
    conn.execute(
        "DELETE FROM videos WHERE match_id = ?1 AND source_id = ?2",
        params![m.matches_id.as_str(), ACLOS_SOURCE_ID],
    )?;
    let mut count = 0;
    for v in &m.videos {
        let exists = std::path::Path::new(&v.video_src).exists();
        let mtime = if exists {
            file_mtime_ms(&v.video_src)
        } else {
            None
        };
        conn.execute(
            "INSERT INTO videos(
                id, match_id, source_id, source_video_id, video_type, name, path,
                poster_path, duration_ms, fps, resolution, size_bytes, mtime_ms,
                video_hash, cover_hash, exists_on_disk, last_seen_at
             )
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                v.video_id,
                m.matches_id,
                ACLOS_SOURCE_ID,
                v.video_id,
                v.video_type,
                v.video_name,
                v.video_src,
                v.video_poster,
                v.video_duration,
                v.video_fps,
                v.video_resolution,
                v.video_size,
                mtime,
                v.video_hash,
                v.cover_hash,
                if exists { 1 } else { 0 },
                now,
            ],
        )?;
        count += 1;
    }
    Ok(count)
}

fn upsert_events(conn: &Connection, m: &MatchRecord) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM events WHERE match_id = ?1",
        params![m.matches_id.as_str()],
    )?;
    let events = normalize_match_events(m);
    for ev in &events {
        let id_hash = sha256_hex(&format!("{}|{}", m.matches_id, ev.dedup_key));
        let id = format!("{}:{}", m.matches_id, &id_hash[..16]);
        conn.execute(
            "INSERT INTO events(
                id, match_id, video_id, source_event_id, event_type, event_time,
                time_ms, seek_ms, playback_seek_ms, round_idx, player_name,
                killer_name, killed_name, agent_name, weapon_path, weapon_name,
                is_headshot, assist_num, confidence, dedup_key, raw_json
             )
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                    ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
            params![
                id,
                m.matches_id.as_str(),
                ev.video_id.as_str(),
                ev.source_event_id.as_str(),
                ev.event_type.as_str(),
                ev.event_time.as_deref(),
                ev.time_ms,
                ev.seek_ms,
                ev.playback_seek_ms,
                ev.round_idx as i64,
                ev.player_name.as_str(),
                ev.killer_name.as_str(),
                ev.killed_name.as_str(),
                ev.agent_name.as_str(),
                ev.weapon_path.as_str(),
                ev.weapon_name.as_str(),
                if ev.is_headshot { 1 } else { 0 },
                ev.assist_num,
                100,
                ev.dedup_key.as_str(),
                ev.raw_json.as_deref(),
            ],
        )?;
    }
    Ok(events.len())
}

#[cfg(test)]
pub fn scrape_wonderful_dir(
    conn: &Connection,
    dir: &Path,
    trigger: &str,
) -> Result<ScrapeSummary, String> {
    scrape_wonderful_dir_with_mode(conn, dir, trigger, ScrapeMode::Full, None)
}

pub fn scrape_wonderful_dir_with_mode(
    conn: &Connection,
    dir: &Path,
    trigger: &str,
    mode: ScrapeMode,
    app: Option<&tauri::AppHandle>,
) -> Result<ScrapeSummary, String> {
    let _scrape_guard = SCRAPE_LOCK
        .lock()
        .map_err(|e| format!("scrape lock poisoned: {e}"))?;
    let start_ms = now_ms();
    let now = start_ms;

    if let Some(a) = app {
        let _ = a.emit(
            "wui://phase",
            ScrapePhaseEvent {
                phase: "opening".into(),
                label: "打开资料库".into(),
                sub: None,
            },
        );
    }

    upsert_source(conn, dir, now).map_err(|e| e.to_string())?;
    let job_id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO scrape_jobs(id, source_id, trigger, started_at, status)
         VALUES(?1, ?2, ?3, ?4, 'running')",
        params![job_id, ACLOS_SOURCE_ID, trigger, now],
    )
    .map_err(|e| e.to_string())?;

    // Build once per scrape (shared across rayon workers). Read-only scan of
    // ACLOS Electron caches; never blocks on missing APPDATA/ACLOS.
    let identity = Arc::new(AclosIdentityIndex::load_default());

    let mut summary = ScrapeSummary::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            let message = format!("read_dir({}): {}", dir.display(), e);
            mark_scrape_job_failed(conn, &job_id, &message);
            return Err(message);
        }
    };

    // Pre-enumerate account files for progress reporting.
    let mut account_files: Vec<(String, std::path::PathBuf, Option<SourceFileMeta>)> = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                let message = format!("enumerate {}: {e}", dir.display());
                mark_scrape_job_failed(conn, &job_id, &message);
                return Err(message);
            }
        };
        if !is_account_file(&entry) {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let path = entry.path();
        let meta = source_file_meta(&path);
        account_files.push((name_str.into_owned(), path, meta));
    }

    let total_accounts = account_files.len();
    let total_size: i64 = account_files
        .iter()
        .filter_map(|(_, _, m)| m.map(|x| x.size_bytes))
        .sum();
    let mut size_done: i64 = 0;

    if let Some(a) = app {
        let _ = a.emit(
            "wui://phase",
            ScrapePhaseEvent {
                phase: "scanning".into(),
                label: "扫描账户".into(),
                sub: if total_accounts > 0 {
                    Some(format!(
                        "{} 个账户 · {} MB",
                        total_accounts,
                        total_size / 1_048_576
                    ))
                } else {
                    Some("未发现账户数据".into())
                },
            },
        );
    }

    // Phase A: identify accounts to parse vs skip
    let mut to_parse: Vec<(usize, &(String, std::path::PathBuf, Option<SourceFileMeta>))> =
        Vec::new();
    for (idx, item) in account_files.iter().enumerate() {
        let (openid, _path, source_meta) = item;
        let snapshot_meta = snapshot_file_meta(dir, openid);

        if matches!(mode, ScrapeMode::Incremental)
            && source_meta
                .map(|meta| account_is_fresh(conn, openid, meta, snapshot_meta))
                .transpose()
                .map_err(|e| e.to_string())?
                .unwrap_or(false)
        {
            // skip — handled in Phase C
        } else {
            to_parse.push((idx, item));
        }
    }

    // Phase B: parallel parsing
    struct ParsedAccount {
        idx: usize,
        openid: String,
        path: std::path::PathBuf,
        source_meta: Option<SourceFileMeta>,
        result: Result<crate::parser::model::WonderfulDbFile, (&'static str, String)>,
        snapshot: AccountSnapshot,
        snapshot_meta: Option<SourceFileMeta>,
    }

    let identity_for_parse = Arc::clone(&identity);
    let parsed: Vec<ParsedAccount> = to_parse
        .par_iter()
        .map(|&(idx, (openid, path, source_meta))| {
            let snapshot_meta = snapshot_file_meta(dir, openid);
            let snapshot =
                read_snapshot_for_account(dir, openid, identity_for_parse.as_ref(), app.is_some());
            let result = parser::parse_wonderful_db(path, openid)
                .map_err(|e| (e.code(), format!("parse {}: {}", path.display(), e)));
            ParsedAccount {
                idx,
                openid: openid.clone(),
                path: path.clone(),
                source_meta: if snapshot.retry { None } else { *source_meta },
                result,
                snapshot,
                snapshot_meta,
            }
        })
        .collect();

    let mut parsed = parsed;
    parsed.sort_by_key(|p| p.idx);

    // Phase C: sequential processing in original index order
    let mut pi = 0;
    for (idx, (openid, _path, source_meta)) in account_files.iter().enumerate() {
        let current = idx + 1;
        let processed_size_done = progress_after_file(size_done, *source_meta);

        if pi >= parsed.len() || parsed[pi].idx != idx {
            // Account was skipped (incremental freshness) — still refresh
            // nick/tag from LevelDB identity (no WonderfulDb re-parse).
            summary.skipped_accounts += 1;
            // Count skipped files toward progress so size_done reaches total.
            size_done = processed_size_done;
            let hint = identity.lookup(openid);
            if hint.nick.is_some() || hint.tag.is_some() {
                let _ = refresh_account_identity(
                    conn,
                    openid,
                    hint.nick.as_deref(),
                    hint.tag.as_deref(),
                    now,
                );
            }
            if let Some(a) = app {
                let _ = a.emit(
                    "wui://account_finished",
                    AccountFinishedEvent {
                        openid: openid.clone(),
                        status: "skipped".into(),
                        current,
                        total: total_accounts,
                        size_bytes_done: size_done,
                        size_bytes_total: total_size,
                        error: None,
                    },
                );
            }
            continue;
        }

        let pa = &mut parsed[pi];
        pi += 1;
        let mut validation = RecordValidation::default();
        let mut settlements_json = None;
        if let Ok(file) = &mut pa.result {
            let result = (|| -> rusqlite::Result<_> {
                let mut settlements = read_cached_settlements(conn, &pa.openid)?;
                merge_settlements(&mut settlements, std::mem::take(&mut pa.snapshot.data.settlements));
                super::reconnect::reconcile(Some(conn), &pa.openid, &mut file.matches, &settlements)?;
                let validation = validate_account_records(conn, &pa.openid, &mut file.matches)?;
                let ids: HashSet<_> = file.matches.iter().map(|m| m.matches_id.as_str()).collect();
                settlements.retain(|id, _| ids.contains(id.as_str()));
                let json = serde_json::to_string(&settlements).expect("settlements are serializable");
                Ok((validation, json))
            })();
            match result {
                Ok((report, json)) => {
                    validation = report;
                    settlements_json = Some(json);
                }
                Err(error) => {
                    let message = format!("validate account records: {error}");
                    mark_scrape_job_failed(conn, &job_id, &message);
                    return Err(message);
                }
            }
        }
        let partial_error = (validation.skipped_records > 0).then(|| {
            serde_json::to_string(&validation).expect("validation counts are serializable")
        });

        if let Some(a) = app {
            let _ = a.emit(
                "wui://account_started",
                AccountStartedEvent {
                    openid: pa.openid.clone(),
                    current,
                    total: total_accounts,
                    size_bytes_done: size_done,
                    size_bytes_total: total_size,
                },
            );
        }
        let account_start = now_ms();

        match &pa.result {
            Ok(file) => {
                let persisted = (|| -> Result<(usize, usize, usize), String> {
                    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
                        .map_err(|e| e.to_string())?;

                    // Empty sources can clear stale matches while retaining verified
                    // names and user preferences for the next recording.
                    if file.matches.is_empty() && partial_error.is_none() {
                        let has_name = pa.snapshot.nick.is_some()
                            || tx.query_row(
                                "SELECT EXISTS(
                                   SELECT 1 FROM account_preferences WHERE openid = ?1
                                     AND TRIM(COALESCE(custom_name, '')) <> ''
                                   UNION ALL
                                   SELECT 1 FROM accounts WHERE openid = ?1
                                     AND former_names_json IS NOT NULL
                                 )",
                                [&pa.openid], |row| row.get::<_, bool>(0),
                            ).map_err(|e| e.to_string())?;
                        if has_name {
                            purge_stale_matches(&tx, &pa.openid, &HashSet::new())
                                .map_err(|error| error.to_string())?;
                            upsert_account(
                                &tx,
                                &pa.openid,
                                &pa.path,
                                pa.source_meta,
                                pa.snapshot_meta,
                                pa.snapshot.nick.clone(),
                                pa.snapshot.tag.clone(),
                                pa.snapshot.former_names.as_deref(),
                                &pa.snapshot.data.achievements,
                                &pa.snapshot.data.match_details,
                                pa.snapshot.valid,
                                settlements_json.as_deref(),
                                None,
                                None,
                                now,
                            )
                            .map_err(|e| e.to_string())?;
                        } else {
                            purge_empty_account(&tx, &pa.openid).map_err(|e| e.to_string())?;
                        }
                        tx.commit().map_err(|e| e.to_string())?;
                        return Ok((0, 0, 0));
                    }

                    upsert_account(
                        &tx,
                        &pa.openid,
                        &pa.path,
                        pa.source_meta,
                        pa.snapshot_meta,
                        pa.snapshot.nick.clone(),
                        pa.snapshot.tag.clone(),
                        pa.snapshot.former_names.as_deref(),
                        &pa.snapshot.data.achievements,
                        &pa.snapshot.data.match_details,
                        pa.snapshot.valid,
                        settlements_json.as_deref(),
                        partial_error.as_deref(),
                        partial_error.as_ref().map(|_| "partial_records"),
                        now,
                    )
                    .map_err(|e| e.to_string())?;

                    let mut videos = 0usize;
                    let mut events = 0usize;
                    for m in &file.matches {
                        upsert_match(&tx, m, now).map_err(|e| e.to_string())?;
                        videos += upsert_videos(&tx, m, now).map_err(|e| e.to_string())?;
                        events += upsert_events(&tx, m).map_err(|e| e.to_string())?;
                    }
                    // A partial source cannot prove old rows are stale. Preserve
                    // those rows until a complete successful read can reconcile them.
                    if partial_error.is_none() {
                        let current_ids: HashSet<&str> =
                            file.matches.iter().map(|m| m.matches_id.as_str()).collect();
                        purge_stale_matches(&tx, &pa.openid, &current_ids)
                            .map_err(|e| e.to_string())?;
                    }
                    tx.commit().map_err(|e| e.to_string())?;
                    Ok((file.matches.len(), videos, events))
                })();

                let (acc_matches, acc_videos, acc_events) = match persisted {
                    Ok(counts) => counts,
                    Err(e) => {
                        let message = format!("persist account {}: {e}", pa.openid);
                        mark_scrape_job_failed(conn, &job_id, &message);
                        if let Some(a) = app {
                            let _ = a.emit(
                                "wui://phase",
                                ScrapePhaseEvent {
                                    phase: "error".into(),
                                    label: "资料库写入失败".into(),
                                    sub: Some(message.clone()),
                                },
                            );
                        }
                        return Err(message);
                    }
                };

                if let Some(message) = &partial_error {
                    let has_warning = super::warning_ack::visible_diagnostics(conn, &pa.openid, message)
                        .map_err(|error| error.to_string())?.0.is_some();
                    summary.errors_seen += usize::from(has_warning);
                    if app.is_some() {
                        crate::app_log::write(
                            if has_warning { crate::app_log::LogLevel::Warn } else { crate::app_log::LogLevel::Info },
                            "account-read",
                            format!(
                                "account={} code=partial_records; valid records updated; {message}",
                                pa.openid
                            ),
                        );
                    }
                }

                if acc_matches == 0 {
                    let acc_duration = now_ms() - account_start;
                    if let Some(a) = app {
                        let _ = a.emit(
                            "wui://account_finished",
                            AccountFinishedEvent {
                                openid: pa.openid.clone(),
                                status: "empty".into(),
                                current,
                                total: total_accounts,
                                size_bytes_done: processed_size_done,
                                size_bytes_total: total_size,
                                error: None,
                            },
                        );
                        let _ = a.emit(
                            "wui://account_loaded",
                            AccountLoadedEvent {
                                openid: pa.openid.clone(),
                                matches_count: 0,
                                videos_count: 0,
                                events_count: 0,
                                status: "empty".into(),
                                error: None,
                                duration_ms: acc_duration,
                                current,
                                total: total_accounts,
                            },
                        );
                    }
                } else {
                    summary.matches_seen += acc_matches;
                    summary.videos_seen += acc_videos;
                    summary.events_seen += acc_events;
                    let acc_duration = now_ms() - account_start;
                    if let Some(a) = app {
                        let _ = a.emit(
                            "wui://account_finished",
                            AccountFinishedEvent {
                                openid: pa.openid.clone(),
                                status: "ok".into(),
                                current,
                                total: total_accounts,
                                size_bytes_done: processed_size_done,
                                size_bytes_total: total_size,
                                error: None,
                            },
                        );
                        let _ = a.emit(
                            "wui://account_loaded",
                            AccountLoadedEvent {
                                openid: pa.openid.clone(),
                                matches_count: acc_matches,
                                videos_count: acc_videos,
                                events_count: acc_events,
                                status: "ok".into(),
                                error: None,
                                duration_ms: acc_duration,
                                current,
                                total: total_accounts,
                            },
                        );
                    }
                }
            }
            Err((code, e)) => {
                if app.is_some() {
                    crate::app_log::write(
                        crate::app_log::LogLevel::Warn,
                        "account-read",
                        format!("account={} code={code}; {e}", pa.openid),
                    );
                }
                let persisted_error = (|| -> rusqlite::Result<()> {
                    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
                    upsert_account(
                        &tx,
                        &pa.openid,
                        &pa.path,
                        pa.source_meta,
                        pa.snapshot_meta,
                        pa.snapshot.nick.clone(),
                        pa.snapshot.tag.clone(),
                        pa.snapshot.former_names.as_deref(),
                        &pa.snapshot.data.achievements,
                        &pa.snapshot.data.match_details,
                        pa.snapshot.valid,
                        settlements_json.as_deref(),
                        Some(e.as_str()),
                        Some(code),
                        now,
                    )?;
                    tx.commit()
                })();
                if let Err(db_error) = persisted_error {
                    let message = format!("persist parse error for {}: {db_error}", pa.openid);
                    mark_scrape_job_failed(conn, &job_id, &message);
                    return Err(message);
                }
                summary.errors_seen += 1;
                let acc_duration = now_ms() - account_start;
                if let Some(a) = app {
                    let _ = a.emit(
                        "wui://account_finished",
                        AccountFinishedEvent {
                            openid: pa.openid.clone(),
                            status: "error".into(),
                            current,
                            total: total_accounts,
                            size_bytes_done: processed_size_done,
                            size_bytes_total: total_size,
                            error: Some(e.clone()),
                        },
                    );
                    let _ = a.emit(
                        "wui://account_loaded",
                        AccountLoadedEvent {
                            openid: pa.openid.clone(),
                            matches_count: 0,
                            videos_count: 0,
                            events_count: 0,
                            status: "error".into(),
                            error: Some(e.clone()),
                            duration_ms: acc_duration,
                            current,
                            total: total_accounts,
                        },
                    );
                }
            }
        }
        size_done = processed_size_done;
    }

    let duration_ms = now_ms() - start_ms;
    summary.size_bytes_done = size_done;
    summary.size_bytes_total = total_size;

    if let Some(a) = app {
        let _ = a.emit(
            "wui://scrape_summary",
            ScrapeSummaryEventData {
                matches_seen: summary.matches_seen,
                videos_seen: summary.videos_seen,
                events_seen: summary.events_seen,
                errors_seen: summary.errors_seen,
                skipped_accounts: summary.skipped_accounts,
                duration_ms,
            },
        );
    }

    let status = if summary.errors_seen > 0 {
        "partial"
    } else {
        "success"
    };
    conn.execute(
        "UPDATE scrape_jobs
         SET finished_at = ?1, status = ?2, matches_seen = ?3, videos_seen = ?4,
             events_seen = ?5, skipped_accounts = ?6, errors_seen = ?7
         WHERE id = ?8",
        params![
            now_ms(),
            status,
            summary.matches_seen as i64,
            summary.videos_seen as i64,
            summary.events_seen as i64,
            summary.skipped_accounts as i64,
            summary.errors_seen as i64,
            job_id,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(summary)
}

/// ACLOS account payloads are regular files whose entire basename is a
/// decimal openid. Keep this predicate shared with the lightweight boot probe
/// so onboarding and the real scraper cannot disagree about whether data is
/// present. Symlinks and numeric directory names are intentionally rejected.
pub(crate) fn is_account_file(entry: &std::fs::DirEntry) -> bool {
    entry.file_type().is_ok_and(|kind| kind.is_file()) && is_account_filename(&entry.file_name())
}

fn is_account_filename(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::db::{migrate, open_memory_for_test};
    use std::path::PathBuf;

    fn write_encrypted_fixture(path: &Path, openid: &str, json: &str) -> Vec<u8> {
        use cbc::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
        let (key, iv) = crate::parser::crypto::derive_key_iv(openid);
        let length = json.len();
        let mut padded = vec![0; length + 16];
        padded[..length].copy_from_slice(json.as_bytes());
        let cipher = cbc::Encryptor::<aes::Aes256>::new_from_slices(&key, &iv)
            .unwrap()
            .encrypt_padded_mut::<Pkcs7>(&mut padded, length)
            .unwrap();
        let bytes = hex::encode(cipher).into_bytes();
        std::fs::write(path, &bytes).unwrap();
        bytes
    }

    fn synthetic_payload(openid: &str, match_id: &str, video_id: &str) -> serde_json::Value {
        serde_json::json!({format!("key_wonderful_list_{openid}"):[{
            "matches_id":match_id,"openID":openid,
            "videos":[{"video_id":video_id,"video_src":""}]
        }]})
    }

    #[test]
    fn reconnect_recovery_uses_unique_shots_across_rescans_and_schema_upgrade() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("wui-reconnect-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let conn = open_memory_for_test().unwrap();
        migrate(&conn).unwrap();

        let stats = json!({
            "kills": 16, "deaths": 8, "assists": 4, "score": 270,
            "rounds_won": 13, "rounds_lost": 9, "has_won": true
        });
        let shots = [
            ("2026-01-01 15:17:12.102", 9, "opponent-a"),
            ("2026-01-01 15:17:32.124", 9, "opponent-b"),
            ("2026-01-01 15:19:09.382", 10, "opponent-c"),
        ].map(|(time, round, victim)| json!({
            "EventName": "Shot", "OpenID": "123", "RoleID": "local-role",
            "AgentName": "Clove", "AgentID": "fixture-agent", "ShootRoleID": "local-role",
            "KilledRoleID": victim, "RoundID": round, "EventTime": time,
            "KillerPlayerName": "Fixture", "KilledPlayerName": victim,
            "KillerIsMe": 1, "KilledIsMe": 0, "GetShotRolePart": 1
        }));
        let rounds: Vec<_> = [(9, &shots[..2]), (10, &shots[2..])].iter().map(|(round, events)| {
            let clips: Vec<_> = events.iter().enumerate().map(|(index, event)| json!({
                "event_id": format!("{round}-{index}"), "event_sTime": 5000 + index * 1000,
                "event_type": "kill", "event_ext": event
            })).collect();
            json!({"round_id": round, "round_clips": [{"round_sTime": 0, "clip_events": clips}]})
        }).collect();
        let canonical = json!({
            "matches_id": "complete-id", "openID": "123", "matches_time": 100,
            "tier": {"tier_before": 0, "tier_after": 0},
            "gameStartTime": "2026-01-01 15:00:00.000", "gameEndTime": "2026-01-01 15:15:00.000",
            "agent": {"agent_id": "fixture-agent", "agent_name": "Clove"},
            "stats": {"kills": 0, "deaths": 0, "assists": 0, "score": 0, "rounds_won": 0, "rounds_lost": 0, "has_won": false,
                "mode_name": "/Modes/Competitive_PrimaryAsset.Competitive"},
            "videos": [{"video_id": "original-video", "video_src": "original.mp4"}]
        });
        let continuation = json!({
            "matches_id": "", "matches_time": 200, "mode": " Competitive ", "gameEndTime": "2026-01-01 15:29:59.000",
            "tier": {"tier_before": "13", "tier_after": 14},
            "stats": stats,
            "videos": [
                {"video_id": "resumed-kills", "video_src": "kills.mp4", "video_type": "击杀集锦",
                 "video_duration": 15000, "rounds": rounds},
                {"video_id": "resumed-moment", "video_src": "moment.mp4", "video_type": "段位晋级"}
            ]
        });
        let result = |id: &str| json!({
            "matches_id": id, "matches_time": 300, "stats": stats,
            "snapshot": {"ss_type": "match", "ss_achieve_type": "mvp", "ss_kill_infos": shots,
                "ss_tier_data": {"tier_before": 0, "tier_after": 0},
                "ss_result_infos": {"GameID": id, "OpenID": "123", "HasWon": 1, "IsDraw": 0,
                    "EventTime": "2026-01-01 15:30:00.000", "KDA": "16/8/4", "Score": "13:9", "Points": "270"}}
        });
        let source = dir.join("123");
        let snapshot = dir.join("snapshot123");
        let source_bytes = write_encrypted_fixture(
            &source, "123", &json!({"key_wonderful_list_123": [canonical, continuation]}).to_string(),
        );
        let good_snapshot = json!({"key_snapshot_list123": [result("complete-id")]});
        let ambiguous_snapshot = json!({"key_snapshot_list123": [result("complete-id"), result("other-id")]});
        write_encrypted_fixture(&snapshot, "123", &ambiguous_snapshot.to_string());
        scrape_wonderful_dir(&conn, &dir, "test").unwrap();
        let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        assert_eq!(view.matches.len(), 1);
        assert_eq!(view.matches[0].stats.kills, 16);
        assert_eq!(view.matches[0].extras["tier"], json!({"tier_before": 0, "tier_after": 0}));
        assert_eq!(view.matches[0].videos.len(), 1);
        assert_eq!(view.scan_notices[0].missing_match_ids, 1);

        let snapshot_bytes = write_encrypted_fixture(&snapshot, "123", &good_snapshot.to_string());
        conn.execute("UPDATE accounts SET settlements_json = NULL", []).unwrap();
        for mode in [ScrapeMode::Incremental, ScrapeMode::Full] {
            let summary = scrape_wonderful_dir_with_mode(&conn, &dir, "test", mode, None).unwrap();
            assert_eq!((summary.matches_seen, summary.videos_seen, summary.events_seen), (1, 3, 3));
            let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
            let m = &view.matches[0];
            assert_eq!(m.matches_id, "complete-id");
            assert_eq!((m.stats.kills, m.stats.deaths, m.stats.assists, m.stats.score), (16, 8, 4, 270));
            assert_eq!((m.stats.rounds_won, m.stats.rounds_lost, m.stats.has_won), (13, 9, true));
            assert_eq!(m.game_end_time, "2026-01-01 15:30:00.000");
            assert_eq!(m.extras["tier"], json!({"tier_before": 13, "tier_after": 14}));
            assert_eq!(m.videos.len(), 3);
            assert!(view.scan_notices.is_empty());
            let events: i64 = conn.query_row("SELECT count(*) FROM events", [], |row| row.get(0)).unwrap();
            assert_eq!(events, 3);
        }
        assert_eq!(std::fs::read(&source).unwrap(), source_bytes);
        assert_eq!(std::fs::read(&snapshot).unwrap(), snapshot_bytes);

        let mut compact_snapshot = good_snapshot.clone();
        compact_snapshot["key_snapshot_list123"][0]["snapshot"]["ss_kill_infos"] = json!([]);

        let history = crate::library::history::ImportState::default();
        let history_conn = open_memory_for_test().unwrap();
        migrate(&history_conn).unwrap();
        let media = dir.join("media");
        std::fs::create_dir(&media).unwrap();
        for name in ["original.mp4", "kills.mp4", "moment.mp4"] {
            std::fs::write(media.join(name), b"fixture").unwrap();
        }
        let db_token = history.select("database".into(), dir.clone()).unwrap();
        let video_token = history.select("videos".into(), media).unwrap();
        for snapshot_state in [good_snapshot, compact_snapshot] {
            write_encrypted_fixture(&snapshot, "123", &snapshot_state.to_string());
            let current = scrape_wonderful_dir(&conn, &dir, "test").unwrap();
            assert_eq!((current.matches_seen, current.videos_seen, current.events_seen), (1, 3, 3));
            let draft = history.preview(&db_token.token, &video_token.token, "Fixture", &history_conn).unwrap();
            assert_eq!(draft.found_videos, 3);
            history.commit(&draft.token, &history_conn).unwrap();
            let imported = crate::library::db::load_library_view(&history_conn, "fixture").unwrap();
            assert_eq!(imported.matches.len(), 1);
            assert_eq!(imported.matches[0].stats.kills, 16);
            assert_eq!(imported.matches[0].extras["tier"], json!({"tier_before": 13, "tier_after": 14}));
            assert_eq!(imported.matches[0].videos.len(), 3);
        }
        assert_eq!(std::fs::read(&source).unwrap(), source_bytes);

        std::fs::remove_file(&snapshot).unwrap();
        let summary = scrape_wonderful_dir(&conn, &dir, "test").unwrap();
        assert_eq!((summary.matches_seen, summary.videos_seen, summary.events_seen), (1, 3, 3));
        let fresh = scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Incremental, None).unwrap();
        assert_eq!(fresh.skipped_accounts, 1);

        // Model a schema-10 index whose source metadata is still fresh and whose
        // verified continuation was indexed with the original placeholder rank.
        write_encrypted_fixture(
            &dir.join("456"),
            "456",
            &synthetic_payload("456", "unrelated-match", "unrelated-video").to_string(),
        );
        let incremental = || {
            scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Incremental, None)
                .unwrap()
        };
        assert_eq!(incremental().skipped_accounts, 1);
        let raw: String = conn
            .query_row(
                "SELECT raw_json FROM matches WHERE id = ?1",
                ["complete-id"],
                |row| row.get(0),
            )
            .unwrap();
        let mut old_match: MatchRecord = serde_json::from_str(&raw).unwrap();
        old_match
            .extras
            .insert("tier".into(), json!({"tier_before": 0, "tier_after": 0}));
        upsert_match(&conn, &old_match, now_ms()).unwrap();
        conn.execute(
            "UPDATE meta SET value = '10' WHERE key = 'schema_version'",
            [],
        ).unwrap();
        assert_eq!(incremental().skipped_accounts, 2);

        migrate(&conn).unwrap();
        let upgraded = incremental();
        assert_eq!((upgraded.skipped_accounts, upgraded.matches_seen), (1, 1));
        let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        let repaired = view.matches.iter().find(|m| m.matches_id == "complete-id").unwrap();
        assert_eq!(
            repaired.extras["tier"],
            json!({"tier_before": 13, "tier_after": 14})
        );
        migrate(&conn).unwrap();
        assert_eq!(incremental().skipped_accounts, 2);
        assert_eq!(std::fs::read(&source).unwrap(), source_bytes);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn snapshot_failures_preserve_metadata_and_retry_without_source_changes() {
        let dir = std::env::temp_dir().join(format!("wui-snapshot-retry-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let conn = open_memory_for_test().unwrap();
        migrate(&conn).unwrap();
        let source = write_encrypted_fixture(
            &dir.join("123"),
            "123",
            &synthetic_payload("123", "fixture-match", "fixture-video").to_string(),
        );
        let snapshot = write_encrypted_fixture(
            &dir.join("snapshot123"),
            "123",
            r#"{"key_snapshot_list123":[{"matches_id":"fixture-match","snapshot":{"ss_nick":"Fixture","ss_type":"match","ss_achieve_type":"mvp","ss_result_infos":{"HasWon":true}}}]}"#,
        );
        scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Full, None).unwrap();
        for bad in [b"not hex".as_slice(), b"".as_slice()] {
            std::fs::write(dir.join("snapshot123"), bad).unwrap();
            for mode in [ScrapeMode::Full, ScrapeMode::Incremental] {
                let result =
                    scrape_wonderful_dir_with_mode(&conn, &dir, "test", mode, None).unwrap();
                assert_eq!(result.skipped_accounts, 0);
                let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
                assert_eq!(view.accounts[0].nick.as_deref(), Some("Fixture"));
                assert_eq!(view.accounts[0].achievements.len(), 1);
                assert_eq!(view.accounts[0].match_details[0].has_won, Some(true));
                assert_eq!(view.matches.len(), 1);
            }
        }
        std::fs::write(dir.join("snapshot123"), &snapshot).unwrap();
        let repaired =
            scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Incremental, None)
                .unwrap();
        assert_eq!(repaired.skipped_accounts, 0);
        let fresh =
            scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Incremental, None)
                .unwrap();
        assert_eq!(fresh.skipped_accounts, 1);
        // A rotated snapshot may contain only the new nickname.
        write_encrypted_fixture(
            &dir.join("snapshot123"),
            "123",
            r#"{"key_snapshot_list123":[{"matches_time":10,"matches_id":"fixture-match","snapshot":{"ss_nick":"Renamed","ss_nick_id":"9001","ss_type":"match","ss_achieve_type":"mvp"}}]}"#,
        );
        scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Incremental, None)
            .unwrap();
        let renamed = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        assert_eq!(renamed.accounts[0].nick.as_deref(), Some("Renamed"));
        assert_eq!(renamed.accounts[0].tag.as_deref(), Some("9001"));
        assert_eq!(renamed.accounts[0].former_names, ["Fixture"]);

        std::fs::remove_file(dir.join("snapshot123")).unwrap();
        scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Full, None).unwrap();
        let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        assert_eq!(view.accounts[0].achievements.len(), 1);
        assert_eq!(std::fs::read(dir.join("123")).unwrap(), source);
        write_encrypted_fixture(&dir.join("123"), "123", r#"{"future_field":[]}"#);
        let invalid =
            scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Full, None).unwrap();
        assert_eq!(invalid.errors_seen, 1);
        assert_eq!(
            crate::library::db::load_library_view(&conn, "fixture")
                .unwrap()
                .matches
                .len(),
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mixed_incomplete_records_refresh_valid_matches_and_preserve_prior_data() {
        let dir = std::env::temp_dir().join(format!("wui-partial-records-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let conn = open_memory_for_test().unwrap();
        migrate(&conn).unwrap();
        let old = synthetic_payload("123", "old-match", "old-video");
        write_encrypted_fixture(&dir.join("123"), "123", &old.to_string());
        scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Full, None).unwrap();
        conn.execute("INSERT INTO account_preferences(openid,custom_name,sort_order,updated_at) VALUES('123','Saved name',0,1)", []).unwrap();
        let mut mixed = synthetic_payload("123", "new-match", "new-video");
        // Match the real failure shape: incomplete clips have videos but no
        // match identity/account/start time, alongside complete new matches.
        mixed["key_wonderful_list_123"][0]["openID"] = serde_json::json!("");
        mixed["key_wonderful_list_123"].as_array_mut().unwrap().push(serde_json::json!({
            "matches_id":"", "mode":"competitive", "videos":[{"video_id":"incomplete-video","video_type":"战技测试"}]
        }));
        mixed["key_wonderful_list_123"].as_array_mut().unwrap().push(serde_json::json!({
            "matches_id":"", "videos":[{"video_id":"highlight-without-match","video_type":"击杀集锦"}]
        }));
        let bytes = write_encrypted_fixture(&dir.join("123"), "123", &mixed.to_string());
        for (mode, expected) in [
            (ScrapeMode::Full, (1, 0, 0)),
            (ScrapeMode::Incremental, (0, 0, 1)),
            (ScrapeMode::Full, (1, 0, 0)),
        ] {
            let summary = scrape_wonderful_dir_with_mode(&conn, &dir, "test", mode, None).unwrap();
            assert_eq!(
                (
                    summary.matches_seen,
                    summary.errors_seen,
                    summary.skipped_accounts
                ),
                expected
            );
            let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
            assert_eq!(
                view.matches.len(),
                2,
                "new match must load without deleting old data"
            );
            assert_eq!(view.total_errors, 0);
            assert_eq!(view.scan_notices[0].missing_match_ids, 1);
            let account = &view.accounts[0];
            assert!(account.error.is_none());
            assert_eq!(account.custom_name.as_deref(), Some("Saved name"));
            let detail = crate::library::db::load_match_rounds(&conn, "123", "new-match").unwrap();
            assert_eq!(
                detail.open_id, "123",
                "source filename supplies omitted account identity"
            );
            assert_eq!(detail.videos[0].video_id, "new-video");
            assert_eq!(std::fs::read(dir.join("123")).unwrap(), bytes);
        }
        // An entirely incomplete source cannot masquerade as an empty library.
        mixed["key_wonderful_list_123"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        write_encrypted_fixture(&dir.join("123"), "123", &mixed.to_string());
        scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Full, None).unwrap();
        assert_eq!(
            crate::library::db::load_library_view(&conn, "fixture")
                .unwrap()
                .matches
                .len(),
            2
        );
        // Once the source becomes complete, clear the warning and reconcile normally.
        let complete = synthetic_payload("123", "new-match", "new-video");
        write_encrypted_fixture(&dir.join("123"), "123", &complete.to_string());
        let summary =
            scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Incremental, None)
                .unwrap();
        assert_eq!(summary.errors_seen, 0);
        let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        assert!(view.accounts[0].error.is_none());
        assert_eq!(view.matches.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn incremental_scan_skips_unchanged_account_with_training_and_missing_id_records() {
        let dir = std::env::temp_dir().join(format!("wui-partial-skip-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let conn = open_memory_for_test().unwrap();
        migrate(&conn).unwrap();
        let payload = serde_json::json!({
            "key_wonderful_list_123": [
                {"matches_id":"valid-match","openID":"123","videos":[{"video_id":"v1","video_src":"","video_type":"击杀集锦"}]},
                {"matches_id":"","videos":[{"video_id":"v-train","video_src":"","video_type":"战技测试"}]},
                {"matches_id":"","videos":[{"video_id":"v-miss","video_src":"","video_type":"击杀集锦"}]}
            ]
        });
        write_encrypted_fixture(&dir.join("123"), "123", &payload.to_string());
        let first =
            scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Incremental, None)
                .unwrap();
        assert_eq!(first.skipped_accounts, 0);
        assert_eq!(first.matches_seen, 1);

        let second =
            scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Incremental, None)
                .unwrap();
        assert_eq!(second.skipped_accounts, 1);
        let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        assert_eq!(view.matches.len(), 1);
        assert_eq!(view.scan_notices.len(), 1);
        assert_eq!(view.scan_notices[0].missing_match_ids, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "explicit local source/index copies required; never uses the live library"]
    fn real_source_recovery_in_isolated_index() {
        let root = std::fs::canonicalize(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("out"),
        )
        .unwrap();
        let source = std::fs::canonicalize(
            std::env::var("WUI_TEST_SOURCE_COPY").expect("source copy required"),
        )
        .unwrap();
        let database = std::fs::canonicalize(
            std::env::var("WUI_TEST_INDEX_COPY").expect("index copy required"),
        )
        .unwrap();
        assert!(source.starts_with(&root) && database.starts_with(&root));
        assert_eq!(database.file_name().unwrap(), "library-test.db");
        let conn = Connection::open(&database).unwrap();
        migrate(&conn).unwrap();
        let table_digest = |table: &str| {
            let mut stmt = conn
                .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
                .unwrap();
            let columns = stmt.column_count();
            let rows = stmt
                .query_map([], |r| {
                    Ok((0..columns)
                        .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                        .collect::<Vec<_>>())
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            sha256_hex(&format!("{rows:?}"))
        };
        let protected = [
            "history_devices",
            "history_accounts",
            "history_matches",
            "history_videos",
            "account_preferences",
        ];
        let before: Vec<_> = protected.iter().map(|t| table_digest(t)).collect();
        let mut expected = Vec::new();
        let mut sources = Vec::new();
        let mut new_matches = 0;
        for entry in std::fs::read_dir(&source)
            .unwrap()
            .flatten()
            .filter(is_account_file)
        {
            let path = entry.path();
            let id = entry.file_name().to_string_lossy().into_owned();
            sources.push((path.clone(), std::fs::read(&path).unwrap()));
            let parsed = parser::parse_wonderful_db(&path, &id).unwrap();
            for m in parsed
                .matches
                .into_iter()
                .filter(|m| !m.matches_id.trim().is_empty())
            {
                let exists: bool = conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM matches WHERE id=?1)",
                        [&m.matches_id],
                        |r| r.get(0),
                    )
                    .unwrap();
                if !exists {
                    new_matches += 1;
                }
                expected.push((id.clone(), m));
            }
        }
        assert!(
            new_matches > 0,
            "fixture must exercise actual missing new records"
        );
        let summary =
            scrape_wonderful_dir_with_mode(&conn, &source, "test", ScrapeMode::Full, None).unwrap();
        let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        let mut verified_videos = 0;
        for (id, m) in &expected {
            let detail = crate::library::db::load_match_rounds(&conn, id, &m.matches_id).unwrap();
            assert_eq!(&detail.open_id, id);
            assert!(view
                .matches
                .iter()
                .any(|loaded| loaded.matches_id == m.matches_id && loaded.open_id == *id));
            for v in &m.videos {
                assert!(
                    detail
                        .videos
                        .iter()
                        .any(|loaded| loaded.video_id == v.video_id
                            && loaded.video_src == v.video_src)
                );
                verified_videos += 1;
            }
        }
        let first_count = view.matches.len();
        scrape_wonderful_dir_with_mode(&conn, &source, "test", ScrapeMode::Incremental, None)
            .unwrap();
        assert_eq!(
            crate::library::db::load_library_view(&conn, "fixture")
                .unwrap()
                .matches
                .len(),
            first_count
        );
        let after: Vec<_> = protected.iter().map(|t| table_digest(t)).collect();
        assert_eq!(before, after);
        for (path, bytes) in sources {
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
        println!("isolated recovery: new_matches={new_matches}, valid_matches={}, videos_verified={verified_videos}, partial_accounts={}, history_and_preferences_unchanged=true, source_copies_unchanged=true",expected.len(),summary.errors_seen);
    }

    #[test]
    fn conflicts_are_isolated_without_source_order_winners_or_owner_changes() {
        let conn = open_memory_for_test().unwrap();
        migrate(&conn).unwrap();
        let record = |id: &str, owner: &str, video: &str| MatchRecord {
            matches_id: id.into(),
            open_id: owner.into(),
            videos: vec![crate::parser::model::VideoItem {
                video_id: video.into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let existing = record("existing", "456", "owned-video");
        upsert_match(&conn, &existing, 1).unwrap();
        upsert_videos(&conn, &existing, 1).unwrap();
        let cases = vec![
            record("good", "123", "good-video"),
            record("duplicate", "123", "dup-a"),
            record("duplicate", "123", "dup-b"),
            record("conflict-a", "123", "shared"),
            record("conflict-b", "123", "shared"),
            record("existing", "123", "new-id"),
            record("foreign", "456", "foreign-video"),
            record("steals-video", "123", "owned-video"),
            record("missing-video", "123", ""),
        ];
        for reversed in [false, true] {
            let mut records = cases.clone();
            if reversed {
                records.reverse();
            }
            let report = validate_account_records(&conn, "123", &mut records).unwrap();
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].matches_id, "good");
            assert_eq!(report.skipped_records, 8);
            assert_eq!(report.duplicate_match_ids, 2);
            assert_eq!(
                conn.query_row("SELECT openid FROM matches WHERE id='existing'", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
                "456"
            );
            assert_eq!(
                conn.query_row(
                    "SELECT match_id FROM videos WHERE id='owned-video'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                "existing"
            );
        }
    }

    #[test]
    fn duplicate_video_conflicts_preserve_account_and_do_not_stop_other_accounts() {
        let dir = std::env::temp_dir().join(format!("wui-duplicate-video-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let conn = open_memory_for_test().unwrap();
        migrate(&conn).unwrap();
        let mut first = synthetic_payload("123", "match-a", "video-a");
        let mut second = synthetic_payload("456", "match-b", "video-b");
        write_encrypted_fixture(&dir.join("123"), "123", &first.to_string());
        write_encrypted_fixture(&dir.join("456"), "456", &second.to_string());
        scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Full, None).unwrap();
        let same = first["key_wonderful_list_123"][0]["videos"][0].clone();
        first["key_wonderful_list_123"][0]["videos"]
            .as_array_mut()
            .unwrap()
            .push(same);
        write_encrypted_fixture(&dir.join("123"), "123", &first.to_string());
        let dedup =
            scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Full, None).unwrap();
        assert_eq!((dedup.errors_seen, dedup.videos_seen), (0, 2));
        let mut conflicting = first["key_wonderful_list_123"][0].clone();
        conflicting["matches_id"] = serde_json::json!("match-c");
        first["key_wonderful_list_123"]
            .as_array_mut()
            .unwrap()
            .push(conflicting);
        second["key_wonderful_list_456"][0]["stats"] = serde_json::json!({"score":99});
        write_encrypted_fixture(&dir.join("123"), "123", &first.to_string());
        write_encrypted_fixture(&dir.join("456"), "456", &second.to_string());
        let result =
            scrape_wonderful_dir_with_mode(&conn, &dir, "test", ScrapeMode::Full, None).unwrap();
        assert_eq!(result.errors_seen, 1);
        let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        assert_eq!(view.matches.len(), 2);
        assert_eq!(
            view.accounts
                .iter()
                .find(|a| a.openid == "123")
                .unwrap()
                .error_code
                .as_deref(),
            Some("partial_records")
        );
        assert_eq!(
            view.matches
                .iter()
                .find(|m| m.open_id == "456")
                .unwrap()
                .stats
                .score,
            99
        );
        assert_eq!(
            conn.query_row("SELECT match_id FROM videos WHERE id='video-a'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "match-a"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn encrypted_empty_data_clears_errors_keeps_identity_and_is_readonly() {
        let dir = std::env::temp_dir().join(format!("wui-empty-account-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("123");
        let snapshot_path = dir.join("snapshot123");
        let snapshot_bytes = write_encrypted_fixture(
            &snapshot_path,
            "123",
            r#"{"key_snapshot_list123":[{"matches_id":"fixture-match","snapshot":{"ss_nick":"Fixture","ss_nick_id":"001","ss_type":"match","ss_achieve_type":"","ss_result_infos":{"IsDraw":"1","HasWon":0}}},{"matches_id":"clip","snapshot":{"ss_type":"video","ss_achieve_type":"","ss_result_infos":{"HasWon":true}}}]}"#,
        );
        let conn = open_memory_for_test().unwrap();
        migrate(&conn).unwrap();
        std::fs::write(&path, b"not hex").unwrap();
        let first = scrape_wonderful_dir(&conn, &dir, "manual").unwrap();
        assert_eq!(first.errors_seen, 1);
        let failed = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        assert_eq!(
            failed.accounts[0].error_code.as_deref(),
            Some("invalid_file")
        );
        conn.execute(
            "INSERT INTO account_preferences(openid, custom_name, updated_at) VALUES('123', 'Alias', 1)",
            [],
        )
        .unwrap();

        for json in ["{}", r#"{"key_wonderful_list_123":[]}"#] {
            let bytes = write_encrypted_fixture(&path, "123", json);
            let summary = scrape_wonderful_dir_with_mode(
                &conn,
                &dir,
                "manual",
                ScrapeMode::Incremental,
                None,
            )
            .unwrap();
            assert_eq!((summary.errors_seen, summary.matches_seen), (0, 0));
            let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
            assert_eq!(view.accounts.len(), 1);
            assert_eq!(view.total_errors, 0);
            let account = &view.accounts[0];
            assert_eq!(account.nick.as_deref(), Some("Fixture"));
            assert_eq!(account.custom_name.as_deref(), Some("Alias"));
            assert_eq!(account.match_count, 0);
            assert_eq!(account.match_details.len(), 1);
            assert_eq!(
                account.match_details[0].achievement.as_deref(),
                Some("normal")
            );
            assert_eq!(account.match_details[0].is_draw, Some(true));
            assert_eq!(account.match_details[0].has_won, Some(false));
            assert!(account.error.is_none() && account.error_code.is_none());
            conn.execute(
                "UPDATE accounts SET match_details_json = NULL WHERE openid = '123'",
                [],
            )
            .unwrap();
            let refreshed = scrape_wonderful_dir_with_mode(
                &conn,
                &dir,
                "manual",
                ScrapeMode::Incremental,
                None,
            )
            .unwrap();
            assert_eq!(
                refreshed.skipped_accounts, 0,
                "legacy accounts must refresh snapshot metadata once"
            );
            let skipped = scrape_wonderful_dir_with_mode(
                &conn,
                &dir,
                "manual",
                ScrapeMode::Incremental,
                None,
            )
            .unwrap();
            assert_eq!(skipped.skipped_accounts, 1);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        assert_eq!(std::fs::read(&snapshot_path).unwrap(), snapshot_bytes);
        // A local display override also retains an empty account without a snapshot.
        // Anonymous shells must stay out of persisted account statistics.
        std::fs::remove_file(&snapshot_path).unwrap();
        write_encrypted_fixture(&dir.join("456"), "456", "{}");
        let summary =
            scrape_wonderful_dir_with_mode(&conn, &dir, "manual", ScrapeMode::Full, None).unwrap();
        assert_eq!(summary.errors_seen, 0);
        let view = crate::library::db::load_library_view(&conn, "fixture").unwrap();
        assert_eq!(view.accounts.len(), 1);
        assert_eq!(view.accounts[0].custom_name.as_deref(), Some("Alias"));
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM accounts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn fixture_dir() -> PathBuf {
        if let Ok(dir) = std::env::var("WONDERFUL_DB_DIR") {
            PathBuf::from(dir)
        } else {
            let base = std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_default();
            PathBuf::from(base).join(r"AppData\Roaming\ACLOS\WonderfulDb")
        }
    }

    #[test]
    fn completed_file_progress_includes_the_current_account_bytes() {
        let meta = SourceFileMeta {
            size_bytes: 3_753_199,
            mtime_ms: Some(1),
        };
        assert_eq!(progress_after_file(1024, Some(meta)), 3_754_223);
        assert_eq!(progress_after_file(1024, None), 1024);
        assert_eq!(progress_after_file(i64::MAX - 2, Some(meta)), i64::MAX);
    }

    #[test]
    fn scrape_real_wonderfuldb_is_idempotent_when_fixture_exists() {
        let dir = fixture_dir();
        if !dir.join("4807045517549591240").exists() {
            eprintln!("skip: real WonderfulDb fixture not present");
            return;
        }

        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");

        let first = scrape_wonderful_dir(&conn, &dir, "manual").expect("first scrape succeeds");
        let second = scrape_wonderful_dir(&conn, &dir, "manual").expect("second scrape succeeds");

        assert!(first.matches_seen >= 1);
        assert_eq!(first.matches_seen, second.matches_seen);

        let match_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM matches", [], |row| row.get(0))
            .expect("count matches");
        let distinct_matches: i64 = conn
            .query_row("SELECT COUNT(DISTINCT id) FROM matches", [], |row| {
                row.get(0)
            })
            .expect("count distinct matches");
        assert_eq!(match_rows, distinct_matches);
    }

    #[test]
    fn load_library_view_returns_scraped_matches_when_fixture_exists() {
        let dir = fixture_dir();
        if !dir.join("4807045517549591240").exists() {
            eprintln!("skip: real WonderfulDb fixture not present");
            return;
        }

        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");
        scrape_wonderful_dir(&conn, &dir, "manual").expect("scrape succeeds");

        let view = crate::library::db::load_library_view(&conn, dir.to_string_lossy())
            .expect("load view succeeds");
        assert!(!view.accounts.is_empty());
        assert!(!view.matches.is_empty());
        assert!(view
            .matches
            .iter()
            .all(|m| m.videos.iter().all(|v| v.rounds.is_empty())));
        assert!(view.accounts.iter().any(|a| !a.achievements.is_empty()));
    }

    #[test]
    fn load_match_rounds_returns_full_rounds_from_library_when_fixture_exists() {
        let dir = fixture_dir();
        if !dir.join("4807045517549591240").exists() {
            eprintln!("skip: real WonderfulDb fixture not present");
            return;
        }

        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");
        scrape_wonderful_dir(&conn, &dir, "manual").expect("scrape succeeds");

        let view = crate::library::db::load_library_view(&conn, dir.to_string_lossy())
            .expect("load view succeeds");
        // Prefer a known fixture openid when it still has highlight data; otherwise
        // any scraped match (some local accounts may only retain empty 96-byte shells).
        let bulk_match = view
            .matches
            .iter()
            .find(|m| m.open_id == "4807045517549591240")
            .or_else(|| view.matches.first())
            .expect("scraped library has at least one match");
        assert!(bulk_match.videos.iter().all(|v| v.rounds.is_empty()));

        let full = crate::library::db::load_match_rounds(
            &conn,
            &bulk_match.open_id,
            &bulk_match.matches_id,
        )
        .expect("full match loads from sqlite");

        assert_eq!(full.matches_id, bulk_match.matches_id);
        assert!(full.videos.iter().any(|v| !v.rounds.is_empty()));
    }

    #[test]
    fn scrape_persists_normalized_events_when_fixture_exists() {
        let dir = fixture_dir();
        if !dir.join("4807045517549591240").exists() {
            eprintln!("skip: real WonderfulDb fixture not present");
            return;
        }

        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");
        let summary = scrape_wonderful_dir(&conn, &dir, "manual").expect("scrape succeeds");

        let event_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
            .expect("count normalized events");
        let duplicate_dedup_keys: i64 = conn
            .query_row(
                "SELECT COUNT(*)
                 FROM (
                   SELECT match_id, dedup_key
                   FROM events
                   GROUP BY match_id, dedup_key
                   HAVING COUNT(*) > 1
                 )",
                [],
                |row| row.get(0),
            )
            .expect("count duplicate dedup keys");

        assert!(
            event_rows > 0,
            "scrape should persist normalized event rows"
        );
        assert_eq!(summary.events_seen as i64, event_rows);
        assert_eq!(duplicate_dedup_keys, 0);
    }

    #[test]
    fn scrape_records_account_error_when_account_file_fails_to_parse() {
        let dir = std::env::temp_dir().join(format!("wonderful-ui-bad-aclos-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir created");
        let account_path = dir.join("1234567890");
        std::fs::write(&account_path, b"not hex").expect("bad fixture written");

        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");

        let summary = scrape_wonderful_dir(&conn, &dir, "manual").expect("scrape completes");
        let view = crate::library::db::load_library_view(&conn, dir.to_string_lossy())
            .expect("load view succeeds");

        std::fs::remove_dir_all(&dir).expect("temp dir removed");

        assert_eq!(summary.errors_seen, 1);
        assert_eq!(view.total_errors, 1);
        assert_eq!(view.accounts.len(), 1);
        assert_eq!(view.accounts[0].openid, "1234567890");
        assert_eq!(view.accounts[0].match_count, 0);
        assert_eq!(view.accounts[0].error_code.as_deref(), Some("invalid_file"));
        assert!(view.accounts[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("parse")));
    }

    #[test]
    fn incremental_scrape_skips_unchanged_account_without_reparsing() {
        let dir =
            std::env::temp_dir().join(format!("wonderful-ui-incremental-skip-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir created");
        let account_path = dir.join("1234567890");
        std::fs::write(&account_path, b"not hex").expect("bad fixture written");
        let meta = std::fs::metadata(&account_path).expect("fixture metadata");
        let source_mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);

        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");
        conn.execute(
            "INSERT INTO accounts(
                openid, source_id, source_path, source_size_bytes, source_mtime_ms,
                last_seen_at, match_details_json, settlements_json
             )
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, '[]', '{}')",
            params![
                "1234567890",
                ACLOS_SOURCE_ID,
                account_path.to_string_lossy(),
                meta.len() as i64,
                source_mtime_ms,
                now_ms(),
            ],
        )
        .expect("seed unchanged account");

        let summary =
            scrape_wonderful_dir_with_mode(&conn, &dir, "manual", ScrapeMode::Incremental, None)
                .expect("incremental scrape succeeds");
        let status: String = conn
            .query_row(
                "SELECT status FROM scrape_jobs ORDER BY started_at DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("job status exists");

        std::fs::remove_dir_all(&dir).expect("temp dir removed");

        assert_eq!(summary.skipped_accounts, 1);
        assert_eq!(summary.errors_seen, 0);
        assert_eq!(summary.matches_seen, 0);
        assert_eq!(status, "success");
        // Skipped accounts still count toward progress so the bar reaches 100%.
        assert_eq!(summary.size_bytes_total, meta.len() as i64);
        assert_eq!(
            summary.size_bytes_done, summary.size_bytes_total,
            "skipped account size must be included in size_bytes_done"
        );
    }

    #[test]
    fn full_scrape_reparses_unchanged_account() {
        let dir = std::env::temp_dir().join(format!("wonderful-ui-full-rescan-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir created");
        let account_path = dir.join("1234567890");
        std::fs::write(&account_path, b"not hex").expect("bad fixture written");
        let meta = std::fs::metadata(&account_path).expect("fixture metadata");
        let source_mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);

        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");
        conn.execute(
            "INSERT INTO accounts(
                openid, source_id, source_path, source_size_bytes, source_mtime_ms, last_seen_at
             )
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                "1234567890",
                ACLOS_SOURCE_ID,
                account_path.to_string_lossy(),
                meta.len() as i64,
                source_mtime_ms,
                now_ms(),
            ],
        )
        .expect("seed unchanged account");

        let summary = scrape_wonderful_dir_with_mode(&conn, &dir, "manual", ScrapeMode::Full, None)
            .expect("full scrape completes");

        std::fs::remove_dir_all(&dir).expect("temp dir removed");

        assert_eq!(summary.skipped_accounts, 0);
        assert_eq!(summary.errors_seen, 1);
    }

    #[test]
    fn scrape_marks_job_failed_when_source_dir_cannot_be_read() {
        let dir = std::env::temp_dir().join(format!("wonderful-ui-missing-{}", Uuid::new_v4()));
        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");

        let err = scrape_wonderful_dir(&conn, &dir, "manual").expect_err("missing dir errors");
        let status: String = conn
            .query_row("SELECT status FROM scrape_jobs", [], |row| row.get(0))
            .expect("job status exists");
        let message: String = conn
            .query_row("SELECT message FROM scrape_jobs", [], |row| row.get(0))
            .expect("job message exists");

        assert!(err.contains("read_dir"), "{err}");
        assert_eq!(status, "failed");
        assert!(message.contains("read_dir"), "{message}");
    }

    #[test]
    fn upsert_videos_removes_orphan_rows_for_match() {
        use crate::parser::model::{MatchRecord, VideoItem};

        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");

        // Stale video no longer present in the match payload.
        conn.execute(
            "INSERT INTO videos(
                id, match_id, source_id, source_video_id, video_type, name, path,
                duration_ms, fps, size_bytes, exists_on_disk, last_seen_at
             )
             VALUES('old-v', 'match-1', ?1, 'old-v', '击杀集锦', 'old', 'Z:\\old.mp4',
                    1000, 60, 1, 0, 1)",
            params![ACLOS_SOURCE_ID],
        )
        .expect("seed orphan video");

        let m = MatchRecord {
            matches_id: "match-1".into(),
            videos: vec![VideoItem {
                video_id: "new-v".into(),
                video_type: "击杀集锦".into(),
                video_name: "new".into(),
                video_src: "Z:\\new.mp4".into(),
                video_duration: 2000,
                video_fps: 60,
                video_size: 2,
                ..Default::default()
            }],
            ..Default::default()
        };

        let n = upsert_videos(&conn, &m, now_ms()).expect("upsert videos");
        assert_eq!(n, 1);

        let rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM videos WHERE match_id = 'match-1'",
                [],
                |row| row.get(0),
            )
            .expect("count videos");
        assert_eq!(rows, 1);

        let kept: String = conn
            .query_row(
                "SELECT source_video_id FROM videos WHERE match_id = 'match-1'",
                [],
                |row| row.get(0),
            )
            .expect("kept id");
        assert_eq!(kept, "new-v");
    }

    #[test]
    fn purge_stale_matches_removes_dependent_rows_only_for_target_account() {
        let conn = open_memory_for_test().expect("memory db opens");
        migrate(&conn).expect("migration succeeds");
        conn.execute(
            "INSERT INTO matches(id, source_id, source_match_id, openid, matches_time, stats_json, raw_json, last_seen_at)
             VALUES
             ('keep', ?1, 'keep', 'account-a', 2, '{}', '{}', 2),
             ('stale', ?1, 'stale', 'account-a', 1, '{}', '{}', 1),
             ('other', ?1, 'other', 'account-b', 1, '{}', '{}', 1)",
            params![ACLOS_SOURCE_ID],
        )
        .expect("seed matches");
        conn.execute(
            "INSERT INTO videos(id, match_id, source_id, source_video_id, last_seen_at)
             VALUES('stale-video', 'stale', ?1, 'stale-video', 1)",
            params![ACLOS_SOURCE_ID],
        )
        .expect("seed stale video");
        conn.execute(
            "INSERT INTO events(id, match_id, video_id, event_type, time_ms, seek_ms, playback_seek_ms, round_idx, dedup_key)
             VALUES('stale-event', 'stale', 'stale-video', 'kill', 1, 1, 1, 0, 'stale')",
            [],
        )
        .expect("seed stale event");

        let current = HashSet::from(["keep"]);
        let removed =
            purge_stale_matches(&conn, "account-a", &current).expect("stale rows are removed");
        assert_eq!(removed, 1);

        let remaining: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT id FROM matches ORDER BY id")
                .expect("prepare");
            stmt.query_map([], |row| row.get(0))
                .expect("query")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("collect")
        };
        assert_eq!(remaining, vec!["keep", "other"]);
        let dependent_rows: i64 = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM videos WHERE match_id = 'stale') +
                        (SELECT COUNT(*) FROM events WHERE match_id = 'stale')",
                [],
                |row| row.get(0),
            )
            .expect("count dependents");
        assert_eq!(dependent_rows, 0);
    }
}
