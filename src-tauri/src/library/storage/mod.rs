//! App-owned overlay on the immutable ACLOS and historical records.
mod commands;
pub mod duplicates;
mod files;
pub use commands::*;
pub(crate) use files::in_bin;
#[cfg(all(test, windows))]
pub(super) use files::BIN;

use super::{db, now_ms, sha256_hex};
use crate::parser::model::MatchRecord;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const DAY: i64 = 86_400_000;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    account: String,
    match_id: String,
    source: String,
    video_id: String,
    path: String,
    kind: String,
    #[serde(default)] // Entries moved by beta.1 did not store their duration.
    duration_ms: i64,
    time: i64,
    map: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    id: String,
    name: String,
    bytes: u64,
    refs: Vec<Reference>,
    favorite: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    note: String,
    problem: Option<String>,
    deleted_at: i64,
    expires_at: i64,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    item: Item,
    original: PathBuf,
    identity: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    items: Vec<Item>,
    days: i64,
}

fn key(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

fn source(m: &MatchRecord) -> &str {
    m.extras
        .get("source_match_id")
        .and_then(|v| v.as_str())
        .unwrap_or(&m.matches_id)
}

pub(super) fn managed_paths(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    let mut paths = HashSet::new();
    for row in conn
        .prepare("SELECT entry FROM video_trash")?
        .query_map([], |r| r.get::<_, String>(0))?
    {
        let entry: Entry =
            serde_json::from_str(&row?).map_err(|_| rusqlite::Error::InvalidQuery)?;
        paths.extend(entry.item.refs.into_iter().map(|r| r.path));
    }
    Ok(paths)
}

pub(super) fn has_trash(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM video_trash)", [], |r| r.get(0))
}

// A rescan (including a full rebuild of scan-owned rows) must not resurrect clips.
// Historical imports may have lost the location of a file moved to the bin.
pub(super) fn project(conn: &Connection, matches: &mut [MatchRecord]) -> rusqlite::Result<()> {
    let mut paths = HashSet::new();
    let mut missing_ids = HashSet::new();
    for row in conn
        .prepare("SELECT entry FROM video_trash")?
        .query_map([], |r| r.get::<_, String>(0))?
    {
        let entry: Entry =
            serde_json::from_str(&row?).map_err(|_| rusqlite::Error::InvalidQuery)?;
        for r in entry.item.refs {
            paths.insert(key(&r.path));
            if !r.video_id.is_empty() {
                missing_ids.insert((r.account, r.source, r.video_id));
            }
        }
    }
    for m in matches {
        m.extras.remove("wui_cleared");
        if paths.is_empty() {
            continue;
        }
        let src = source(m).to_owned();
        let had_videos = !m.videos.is_empty();
        m.videos.retain(|v| {
            if v.video_src.is_empty() {
                !missing_ids.contains(&(m.open_id.clone(), src.clone(), v.video_id.clone()))
            } else {
                !paths.contains(&key(&v.video_src)) || Path::new(&v.video_src).is_file()
            }
        });
        if had_videos && m.videos.is_empty() {
            m.extras.insert("wui_cleared".into(), true.into());
        }
    }
    Ok(())
}

fn db_err(e: rusqlite::Error) -> String {
    format!("本地资料库操作失败 · {e}")
}

fn retention(conn: &Connection) -> Result<i64> {
    let days = conn
        .query_row("SELECT value FROM meta WHERE key='trash_days'", [], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .map_err(db_err)?;
    Ok(if days.as_deref() == Some("30") { 30 } else { 7 })
}

fn set_days(conn: &Connection, days: i64) -> Result<()> {
    if !matches!(days, 7 | 30) {
        return Err("请选择 7 天或 30 天".into());
    }
    conn.execute(
        "INSERT OR REPLACE INTO meta(key,value) VALUES('trash_days',?1)",
        [days.to_string()],
    )
    .map_err(db_err)?;
    Ok(())
}

fn file_key(entry: &Entry) -> String {
    sha256_hex(&key(&entry.original.to_string_lossy()))
}

#[derive(Clone, Serialize)]
pub struct VideoMark {
    favorite: bool,
    note: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchMarkEntry {
    openid: String,
    match_id: String,
    favorite: bool,
    note: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchFavoriteReport {
    mark: MatchMarkEntry,
    videos_updated: usize,
    videos_skipped: usize,
    updated_paths: Vec<String>,
}

/// 读取全部非空的对局收藏与对局备注（纯 SQLite 查询，不访问视频磁盘）。
fn match_marks(conn: &Connection) -> Result<Vec<MatchMarkEntry>> {
    let mut stmt = conn
        .prepare("SELECT openid, match_id, favorite, note FROM match_marks WHERE favorite != 0 OR note <> ''")
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(MatchMarkEntry {
                openid: r.get(0)?,
                match_id: r.get(1)?,
                favorite: r.get::<_, i64>(2)? != 0,
                note: r.get(3)?,
            })
        })
        .map_err(db_err)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
}

fn upsert_match_mark(
    conn: &Connection,
    openid: &str,
    source_match_id: &str,
    favorite: bool,
    note: &str,
) -> Result<MatchMarkEntry> {
    if !favorite && note.is_empty() {
        conn.execute(
            "DELETE FROM match_marks WHERE openid=?1 AND match_id=?2",
            params![openid, source_match_id],
        )
        .map_err(db_err)?;
    } else {
        conn.execute(
            "INSERT INTO match_marks(openid, match_id, favorite, note) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(openid, match_id) DO UPDATE SET favorite=excluded.favorite, note=excluded.note",
            params![openid, source_match_id, i64::from(favorite), note],
        )
        .map_err(db_err)?;
    }
    Ok(MatchMarkEntry {
        openid: openid.to_owned(),
        match_id: source_match_id.to_owned(),
        favorite,
        note: note.to_owned(),
    })
}

fn read_match_mark(conn: &Connection, openid: &str, source_match_id: &str) -> Result<(bool, String)> {
    conn.query_row(
        "SELECT favorite, note FROM match_marks WHERE openid=?1 AND match_id=?2",
        params![openid, source_match_id],
        |r| Ok((r.get::<_, i64>(0)? != 0, r.get::<_, String>(1)?)),
    )
    .optional()
    .map_err(db_err)
    .map(|v| v.unwrap_or((false, String::new())))
}

/// 编辑或清空单场对局的备注（最多 500 字），按账户与原始对局编号稳定保存。
fn edit_match_note(conn: &Connection, openid: &str, match_id: &str, note: &str) -> Result<MatchMarkEntry> {
    let note = note.trim();
    if note.chars().count() > 500 {
        return Err("备注不能超过 500 字".into());
    }
    let record = db::load_match_rounds(conn, openid, match_id)
        .map_err(|_| "未找到对应对局，请刷新资料库后重试".to_string())?;
    let source_id = source(&record).to_owned();
    let (favorite, _) = read_match_mark(conn, &record.open_id, &source_id)?;
    upsert_match_mark(conn, &record.open_id, &source_id, favorite, note)
}

/// 切换对局收藏状态；收藏时可连带自动收藏局内全部可用视频，取消时可选仅取消对局或一并取消局内视频收藏。
fn set_match_favorite(
    conn: &Connection,
    openid: &str,
    match_id: &str,
    favorite: bool,
    cascade_videos: bool,
) -> Result<MatchFavoriteReport> {
    let record = db::load_match_rounds(conn, openid, match_id)
        .map_err(|_| "未找到对应对局，请刷新资料库后重试".to_string())?;
    let source_id = source(&record).to_owned();
    let (_, existing_note) = read_match_mark(conn, &record.open_id, &source_id)?;

    // 若取消收藏且连带取消局内视频收藏，先读取仍处于对局收藏状态的其他对局集合，保护共用视频文件不被误取消
    let other_starred_matches: HashSet<(String, String)> = if !favorite && cascade_videos {
        conn.prepare("SELECT openid, match_id FROM match_marks WHERE favorite != 0")
            .map_err(db_err)?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_err)?
            .collect::<rusqlite::Result<HashSet<_>>>()
            .map_err(db_err)?
            .into_iter()
            .filter(|(o, m)| !(o == &record.open_id && m == &source_id))
            .collect()
    } else {
        HashSet::new()
    };

    let mut videos_updated = 0usize;
    let mut videos_skipped = 0usize;
    let mut updated_paths = Vec::new();
    let mut processed_keys = HashSet::new();

    let tx = conn.unchecked_transaction().map_err(db_err)?;
    let mark = upsert_match_mark(&tx, &record.open_id, &source_id, favorite, &existing_note)?;

    if cascade_videos {
        for v in &record.videos {
            if v.video_src.is_empty() {
                if favorite {
                    videos_skipped += 1;
                }
                continue;
            }
            let raw_path = Path::new(&v.video_src);
            let resolved = files::resolve(raw_path);
            let physical = match resolved {
                Ok(ref p) => p.clone(),
                Err(_) => {
                    if favorite {
                        videos_skipped += 1;
                    }
                    continue;
                }
            };
            let path_key = sha256_hex(&key(&physical.to_string_lossy()));
            if !processed_keys.insert(path_key.clone()) {
                continue;
            }

            if favorite {
                if v.video_is_processing == Some(true)
                    || !db::is_library_video_path(&tx, &v.video_src).map_err(db_err)?
                    || files::checked(&physical, false, None).is_err()
                {
                    videos_skipped += 1;
                    continue;
                }
                tx.execute(
                    "INSERT OR IGNORE INTO video_favorites(file_key) VALUES(?1)",
                    [&path_key],
                )
                .map_err(db_err)?;
                videos_updated += 1;
                updated_paths.push(v.video_src.clone());
            } else {
                let is_starred: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM video_favorites WHERE file_key=?1)",
                        [&path_key],
                        |r| r.get(0),
                    )
                    .map_err(db_err)?;
                if !is_starred {
                    continue;
                }
                // 如果同一物理文件也被另一场已收藏对局引用，则保留其收藏保护
                let protected_by_other = if other_starred_matches.is_empty() {
                    false
                } else {
                    active_for_path(&tx, &v.video_src)?
                        .map(|e| {
                            e.item
                                .refs
                                .iter()
                                .any(|r| other_starred_matches.contains(&(r.account.clone(), r.source.clone())))
                        })
                        .unwrap_or(false)
                };
                if protected_by_other {
                    videos_skipped += 1;
                    continue;
                }
                tx.execute("DELETE FROM video_favorites WHERE file_key=?1", [&path_key])
                    .map_err(db_err)?;
                videos_updated += 1;
                updated_paths.push(v.video_src.clone());
            }
        }
    }

    tx.commit().map_err(db_err)?;
    Ok(MatchFavoriteReport {
        mark,
        videos_updated,
        videos_skipped,
        updated_paths,
    })
}

// Home only needs metadata. Resolve directory aliases without opening each
// recording or loading the full match JSON a second time.
fn marks(conn: &Connection) -> Result<HashMap<String, VideoMark>> {
    let by_key = conn
        .prepare(
            "SELECT file_key, EXISTS(SELECT 1 FROM video_favorites WHERE file_key=k.file_key),
        coalesce((SELECT note FROM video_notes WHERE file_key=k.file_key),'')
        FROM (SELECT file_key FROM video_favorites UNION SELECT file_key FROM video_notes) k",
        )
        .map_err(db_err)?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                VideoMark {
                    favorite: r.get(1)?,
                    note: r.get(2)?,
                },
            ))
        })
        .map_err(db_err)?
        .collect::<rusqlite::Result<HashMap<_, _>>>()
        .map_err(db_err)?;
    let mut result = HashMap::new();
    if by_key.is_empty() {
        return Ok(result);
    }
    let mut stmt = conn.prepare("SELECT path FROM videos WHERE path<>'' UNION SELECT path FROM history_videos WHERE path<>''").map_err(db_err)?;
    for row in stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(db_err)?
    {
        let path = row.map_err(db_err)?;
        let resolved = files::resolve(Path::new(&path)).unwrap_or_else(|_| PathBuf::from(&path));
        if let Some(mark) = by_key.get(&sha256_hex(&key(&resolved.to_string_lossy()))) {
            result.insert(path, mark.clone());
        }
    }
    Ok(result)
}

fn finalize_entry(
    mut entry: Entry,
    favorite: bool,
    note: String,
) -> Entry {
    entry.item.refs.sort_by(|a, b| {
        (&a.account, &a.match_id, &a.video_id, &a.path).cmp(&(
            &b.account,
            &b.match_id,
            &b.video_id,
            &b.path,
        ))
    });
    let path_key = file_key(&entry);
    entry.item.favorite = favorite;
    entry.item.note = note;
    entry.item.id = sha256_hex(&format!(
        "{path_key}|{}|{}",
        entry.identity,
        serde_json::to_string(&entry.item.refs).unwrap()
    ));
    entry
}

/// 针对单条已登记视频路径定向构建管理条目，避免主页收藏/备注触发全库扫描与全盘文件打开。
fn active_for_path(conn: &Connection, target_path: &str) -> Result<Option<Entry>> {
    if target_path.is_empty() || !db::is_library_video_path(conn, target_path).map_err(db_err)? {
        return Ok(None);
    }
    let target = Path::new(target_path);
    let resolved = files::resolve(target);
    let original = resolved.clone().unwrap_or_else(|_| target.to_owned());
    let target_group = key(&original.to_string_lossy());
    let target_name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let mut candidate_matches: HashSet<(String, String)> = HashSet::new();
    let mut need_full_fallback = false;
    let queries = [
        "SELECT COALESCE(m.openid, ''), v.match_id, v.path FROM videos v JOIN matches m ON m.id = v.match_id WHERE v.path <> ''",
        "SELECT openid, match_id, path FROM history_videos WHERE path <> ''",
    ];
    for sql in queries {
        let mut stmt = conn.prepare(sql).map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(db_err)?;
        for row in rows {
            let (openid, match_id, row_path) = row.map_err(db_err)?;
            let row_name = Path::new(&row_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if row_name != target_name {
                continue;
            }
            let row_orig = files::resolve(Path::new(&row_path))
                .unwrap_or_else(|_| PathBuf::from(&row_path));
            if key(&row_orig.to_string_lossy()) != target_group {
                continue;
            }
            if openid.is_empty() {
                need_full_fallback = true;
                break;
            }
            candidate_matches.insert((openid, match_id));
        }
        if need_full_fallback {
            break;
        }
    }

    if need_full_fallback {
        return Ok(active(conn)?
            .into_iter()
            .find(|e| key(&e.original.to_string_lossy()) == target_group));
    }

    let checked = resolved.and_then(|p| files::checked(&p, false, None));
    let mut entry = Entry {
        item: Item {
            id: String::new(),
            name: target
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            bytes: checked.as_ref().map_or(0, |c| c.bytes),
            refs: vec![],
            favorite: false,
            note: String::new(),
            problem: checked.as_ref().err().map(|s| s.to_string()),
            deleted_at: 0,
            expires_at: 0,
        },
        original,
        identity: checked.map(|c| c.identity).unwrap_or_default(),
    };

    for (openid, match_id) in candidate_matches {
        let Ok(m) = db::load_match_rounds(conn, &openid, &match_id) else {
            continue;
        };
        for v in &m.videos {
            if v.video_src.is_empty() {
                continue;
            }
            let v_path = Path::new(&v.video_src);
            let v_orig = files::resolve(v_path).unwrap_or_else(|_| v_path.to_owned());
            if key(&v_orig.to_string_lossy()) != target_group {
                continue;
            }
            if v.video_is_processing == Some(true) {
                entry.item.problem = Some("录像仍在生成".into());
            }
            entry.item.refs.push(Reference {
                account: m.open_id.clone(),
                match_id: m.matches_id.clone(),
                source: source(&m).to_owned(),
                video_id: v.video_id.clone(),
                path: v.video_src.clone(),
                kind: v.video_type.clone(),
                duration_ms: v.video_duration,
                time: m.matches_time,
                map: m.map.map_name.clone().unwrap_or_default(),
            });
        }
    }

    if entry.item.refs.is_empty() {
        return Ok(None);
    }
    let path_key = file_key(&entry);
    let favorite: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM video_favorites WHERE file_key=?1)",
            [&path_key],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    let note: String = conn
        .query_row(
            "SELECT note FROM video_notes WHERE file_key=?1",
            [&path_key],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or_default();
    Ok(Some(finalize_entry(entry, favorite, note)))
}

fn item_by_path(conn: &Connection, path: &str) -> Result<Item> {
    active_for_path(conn, path)?
        .map(|e| e.item)
        .ok_or_else(|| files::CHANGED.into())
}

fn toggle_favorite(conn: &Connection, path: &str, favorite: bool) -> Result<Item> {
    let mut e = active_for_path(conn, path)?.ok_or_else(|| files::CHANGED.to_string())?;
    if let Some(problem) = &e.item.problem {
        return Err(problem.clone());
    }
    conn.execute(
        if favorite {
            "INSERT OR IGNORE INTO video_favorites(file_key) VALUES(?1)"
        } else {
            "DELETE FROM video_favorites WHERE file_key=?1"
        },
        [file_key(&e)],
    )
    .map_err(db_err)?;
    e.item.favorite = favorite;
    Ok(e.item)
}

fn active(conn: &Connection) -> Result<Vec<Entry>> {
    let favorites = conn
        .prepare("SELECT file_key FROM video_favorites")
        .map_err(db_err)?
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(db_err)?
        .collect::<rusqlite::Result<HashSet<_>>>()
        .map_err(db_err)?;
    let notes = conn
        .prepare("SELECT file_key,note FROM video_notes")
        .map_err(db_err)?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(db_err)?
        .collect::<rusqlite::Result<HashMap<_, _>>>()
        .map_err(db_err)?;
    let view = db::load_library_view(conn, "").map_err(db_err)?;
    let mut groups = HashMap::new();
    for m in view.matches {
        for v in &m.videos {
            let path = Path::new(&v.video_src);
            let resolved = files::resolve(path);
            let original = resolved.clone().unwrap_or_else(|_| path.to_owned());
            let ref_id = Reference {
                account: m.open_id.clone(),
                match_id: m.matches_id.clone(),
                source: source(&m).to_owned(),
                video_id: v.video_id.clone(),
                path: v.video_src.clone(),
                kind: v.video_type.clone(),
                duration_ms: v.video_duration,
                time: m.matches_time,
                map: m.map.map_name.clone().unwrap_or_default(),
            };
            let group = if v.video_src.is_empty() {
                format!("missing:{}", groups.len())
            } else {
                key(&original.to_string_lossy())
            };
            let entry = groups.entry(group).or_insert_with(|| {
                let checked = resolved.and_then(|p| files::checked(&p, false, None));
                Entry {
                    item: Item {
                        id: String::new(),
                        name: path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        bytes: checked.as_ref().map_or(0, |c| c.bytes),
                        refs: vec![],
                        favorite: false,
                        note: String::new(),
                        problem: checked.as_ref().err().map(|s| s.to_string()),
                        deleted_at: 0,
                        expires_at: 0,
                    },
                    original,
                    identity: checked.map(|c| c.identity).unwrap_or_default(),
                }
            });
            if v.video_is_processing == Some(true) {
                entry.item.problem = Some("录像仍在生成".into());
            }
            entry.item.refs.push(ref_id);
        }
    }
    Ok(groups
        .into_values()
        .map(|entry| {
            let path_key = file_key(&entry);
            let fav = favorites.contains(&path_key);
            let note = notes.get(&path_key).cloned().unwrap_or_default();
            finalize_entry(entry, fav, note)
        })
        .collect())
}

fn records(conn: &Connection, include_stored: bool) -> Result<Vec<(String, Entry)>> {
    let mut stmt = conn.prepare("SELECT id,state,entry,expires_at FROM video_trash WHERE state!='purged' AND (?1 OR state!='stored')").map_err(db_err)?;
    let rows = stmt
        .query_map([include_stored], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(db_err)?;
    rows.map(|r| {
        let (id, state, raw, expires) = r.map_err(db_err)?;
        let entry: Entry = serde_json::from_str(&raw).map_err(|_| "回收站记录损坏")?;
        if entry.item.id != id
            || expires != entry.item.expires_at
            || entry.item.deleted_at <= 0
            || !matches!(
                expires.checked_sub(entry.item.deleted_at),
                Some(604800000 | 2592000000)
            )
        {
            return Err("回收站记录校验失败".into());
        }
        Ok((state, entry))
    })
    .collect()
}

fn inventory(conn: &Connection) -> Result<Inventory> {
    let mut items: Vec<_> = active(conn)?.into_iter().map(|e| e.item).collect();
    for (state, mut entry) in records(conn, true)? {
        entry.item.problem = if state != "stored" {
            Some("操作中断，请连接原磁盘后刷新".into())
        } else {
            files::stored(&entry.original, &entry.item.id, false)
                .and_then(|path| files::checked(&path, false, Some(&entry.identity)))
                .err()
                .map(str::to_string)
        };
        items.push(entry.item);
    }
    Ok(Inventory {
        items,
        days: retention(conn)?,
    })
}

fn save_note(conn: &Connection, path_key: &str, note: &str) -> Result<()> {
    if note.is_empty() {
        conn.execute("DELETE FROM video_notes WHERE file_key=?1", [path_key])
    } else {
        conn.execute("INSERT INTO video_notes(file_key,note) VALUES(?1,?2) ON CONFLICT(file_key) DO UPDATE SET note=excluded.note", params![path_key,note])
    }.map(|_| ()).map_err(db_err)
}

fn edit_note(conn: &Connection, id: &str, note: &str, path: Option<&str>) -> Result<()> {
    let note = note.trim();
    if note.chars().count() > 500 {
        return Err("备注不能超过 500 字".into());
    }
    if let Some(raw) = conn
        .query_row(
            "SELECT entry FROM video_trash WHERE id=?1 AND state='stored'",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(db_err)?
    {
        let mut e: Entry = serde_json::from_str(&raw).map_err(|_| "回收站记录损坏")?;
        e.item.note = note.to_owned();
        return write_entry(conn, id, &e);
    }
    let e = if let Some(target) = path.filter(|p| !p.is_empty()) {
        active_for_path(conn, target)?
            .filter(|e| e.item.id == id && !e.original.as_os_str().is_empty())
            .ok_or(files::CHANGED)?
    } else {
        active(conn)?
            .into_iter()
            .find(|e| e.item.id == id && !e.original.as_os_str().is_empty())
            .ok_or(files::CHANGED)?
    };
    save_note(conn, &file_key(&e), note)
}

fn write_entry(conn: &Connection, id: &str, e: &Entry) -> Result<()> {
    let raw = serde_json::to_string(e).map_err(|_| "无法保存回收记录")?;
    conn.execute(
        "UPDATE video_trash SET entry=?2 WHERE id=?1",
        params![id, raw],
    )
    .map(|_| ())
    .map_err(db_err)
}

fn transition(conn: &Connection, id: &str, from: &str, to: &str) -> Result<()> {
    // Keep marks in the journal while the file is in the bin. A new recording
    // at the same path must not inherit them or lose its own marks on purge.
    let tx = conn.unchecked_transaction().map_err(db_err)?;
    let conn = &tx;
    if (from == "moving" && to == "stored")
        || (from == "restoring" && to == "active")
        || to == "purged"
    {
        let raw: String = conn
            .query_row(
                "SELECT entry FROM video_trash WHERE id=?1 AND state=?2",
                params![id, from],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        let mut e: Entry = serde_json::from_str(&raw).map_err(|_| "回收站记录损坏")?;
        let path_key = file_key(&e);
        match to {
            "stored" => {
                save_note(conn, &path_key, "")?;
                conn.execute("DELETE FROM video_favorites WHERE file_key=?1", [&path_key])
                    .map_err(db_err)?;
            }
            "active" => {
                save_note(conn, &path_key, &e.item.note)?;
                if e.item.favorite {
                    conn.execute(
                        "INSERT OR IGNORE INTO video_favorites VALUES(?1)",
                        [&path_key],
                    )
                    .map_err(db_err)?;
                }
            }
            _ => {
                e.item.note.clear();
                e.item.favorite = false;
                write_entry(conn, id, &e)?;
            }
        }
    }
    let changed = if to == "active" {
        conn.execute(
            "DELETE FROM video_trash WHERE id=?1 AND state=?2",
            params![id, from],
        )
    } else {
        conn.execute(
            "UPDATE video_trash SET state=?3 WHERE id=?1 AND state=?2",
            params![id, from, to],
        )
    }
    .map_err(db_err)?;
    if changed != 1 {
        return Err(files::CHANGED.into());
    }
    tx.commit().map_err(db_err)
}

// A durable intent precedes each filesystem change. Recovery only reconciles
// metadata. It never repeats a destructive action based on a pending intent.
fn recover(conn: &Connection) -> Result<()> {
    for (state, e) in records(conn, false)? {
        let Ok(bin) = files::stored(&e.original, &e.item.id, false) else {
            continue;
        };
        let next = if files::checked(&bin, false, Some(&e.identity)).is_ok() {
            "stored"
        } else if matches!(bin.try_exists(), Ok(false))
            && files::checked(&e.original, false, Some(&e.identity)).is_ok()
        {
            "active"
        } else if state == "purging" && matches!(bin.try_exists(), Ok(false)) {
            "purged"
        } else {
            continue;
        };
        transition(conn, &e.item.id, &state, next)?;
    }
    Ok(())
}

fn move_to_bin(conn: &Connection, e: &mut Entry, days: i64, confirmed: bool) -> Result<()> {
    if e.item.favorite && !confirmed {
        return Err("已保护收藏视频".into());
    }
    for r in &e.item.refs {
        if !db::is_library_video_path(conn, &r.path).map_err(db_err)?
            || files::resolve(Path::new(&r.path))? != e.original
        {
            return Err(files::CHANGED.into());
        }
    }
    let checked = files::checked(&e.original, true, Some(&e.identity))?;
    let id = uuid::Uuid::new_v4().to_string();
    let target = files::stored(&e.original, &id, true)?;
    e.item.id = id.clone();
    e.item.deleted_at = now_ms();
    e.item.expires_at = e.item.deleted_at + days * DAY;
    conn.execute(
        "INSERT INTO video_trash(id,state,entry,expires_at) VALUES(?1,'moving',?2,?3)",
        params![
            id,
            serde_json::to_string(e).map_err(|_| "无法创建回收记录")?,
            e.item.expires_at
        ],
    )
    .map_err(db_err)?;
    if let Err(message) = files::rename(&checked.file, &target) {
        transition(conn, &id, "moving", "active")?;
        return Err(message.into());
    }
    drop(checked);
    transition(conn, &id, "moving", "stored")
}

fn from_bin(conn: &Connection, e: &Entry, restore: bool) -> Result<()> {
    let id = &e.item.id;
    let bin = files::stored(&e.original, id, false)?;
    let checked = files::checked(&bin, true, Some(&e.identity))?;
    if restore && e.original.try_exists().unwrap_or(true) {
        return Err("原位置已有同名文件，未覆盖".into());
    }
    let pending = if restore { "restoring" } else { "purging" };
    transition(conn, id, "stored", pending)?;
    let result = if restore {
        files::rename(&checked.file, &e.original)
    } else {
        files::purge(&checked.file)
    };
    drop(checked);
    if let Err(message) = result {
        transition(conn, id, pending, "stored")?;
        return Err(message.into());
    }
    transition(conn, id, pending, if restore { "active" } else { "purged" })
}

#[derive(Deserialize, PartialEq, Copy, Clone)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Trash,
    Restore,
    Purge,
    Favorite,
    Unfavorite,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    done: usize,
    bytes: u64,
    failures: Vec<String>,
    cancelled: bool,
    moved_ids: Vec<String>,
}

fn apply(
    conn: &Connection,
    action: Action,
    ids: Vec<String>,
    confirmed_favorites: &HashSet<String>,
    mut progress: impl FnMut(usize) -> bool,
) -> Result<Report> {
    let mut entries: HashMap<_, _> = if matches!(action, Action::Restore | Action::Purge) {
        records(conn, true)?
            .into_iter()
            .filter(|(state, _)| state == "stored")
            .map(|(_, e)| (e.item.id.clone(), e))
            .collect()
    } else {
        active(conn)?
            .into_iter()
            .map(|e| (e.item.id.clone(), e))
            .collect()
    };
    let days = retention(conn)?;
    let mut report = Report::default();
    for (i, id) in ids.into_iter().enumerate() {
        if !progress(i) {
            report.cancelled = true;
            break;
        }
        let Some(mut e) = entries.remove(&id) else {
            report.failures.push(files::CHANGED.into());
            continue;
        };
        let result = if let Some(problem) = &e.item.problem {
            Err(problem.clone())
        } else {
            match action {
                Action::Trash => move_to_bin(conn, &mut e, days, confirmed_favorites.contains(&id)),
                Action::Restore | Action::Purge => from_bin(conn, &e, action == Action::Restore),
                Action::Favorite | Action::Unfavorite => conn
                    .execute(
                        if action == Action::Favorite {
                            "INSERT OR IGNORE INTO video_favorites(file_key) VALUES(?1)"
                        } else {
                            "DELETE FROM video_favorites WHERE file_key=?1"
                        },
                        [file_key(&e)],
                    )
                    .map(|_| ())
                    .map_err(db_err),
            }
        };
        match result {
            Ok(()) => {
                report.done += 1;
                if action == Action::Trash {
                    report.moved_ids.push(e.item.id.clone());
                }
                report.bytes += e.item.bytes;
            }
            Err(msg) => report.failures.push(format!("{} · {msg}", e.item.name)),
        }
    }
    Ok(report)
}

fn expire(conn: &Connection, at: i64) -> Result<usize> {
    let due: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM video_trash WHERE state='stored' AND expires_at <= ?1)",
            [at],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if !due {
        return Ok(0);
    }
    let mut count = 0;
    for (state, e) in records(conn, true)? {
        if state == "stored" && e.item.expires_at <= at && from_bin(conn, &e, false).is_ok() {
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(all(test, windows))]
pub(super) fn act_on_fixture(conn: &Connection, action: Action) {
    let items = inventory(conn).unwrap().items;
    assert_eq!(items.len(), 1);
    assert_eq!(
        apply(
            conn,
            action,
            vec![items[0].id.clone()],
            &HashSet::new(),
            |_| true
        )
        .unwrap()
        .done,
        1
    );
}

#[cfg(all(test, windows))]
mod tests;
