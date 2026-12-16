use super::duplicates::{self, DuplicateScanReport};
use super::*;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Mutex,
};
use tauri::{Emitter, Manager};

static CANCEL: AtomicBool = AtomicBool::new(false);
static DUP_CANCEL: AtomicBool = AtomicBool::new(false);
static DUP_GEN: AtomicU64 = AtomicU64::new(0);
static PREVIEW: Mutex<Option<std::fs::File>> = Mutex::new(None);

fn with_library<T>(f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let _guard = super::super::scraper::SCRAPE_LOCK
        .lock()
        .map_err(|_| "资料库正在使用")?;
    let conn = db::open_library()?;
    // Prevent another desktop instance from reconciling a live journal intent.
    #[cfg(windows)]
    let _lease = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .share_mode(0)
            .open(db::library_dir()?.join("storage.lock"))
            .map_err(|_| "另一个窗口正在管理视频，请稍后重试")?
    };
    // Flush each journal intent before renaming the only copy of a recording.
    conn.pragma_update(None, "synchronous", "FULL")
        .map_err(db_err)?;
    recover(&conn)?;
    f(&conn)
}

#[tauri::command]
pub async fn storage_inventory() -> Result<Inventory> {
    crate::run_blocking(|| with_library(inventory)).await
}
#[tauri::command]
pub async fn storage_marks() -> Result<HashMap<String, VideoMark>> {
    crate::run_blocking(|| with_library(marks)).await
}

#[tauri::command]
pub async fn storage_match_marks() -> Result<Vec<MatchMarkEntry>> {
    crate::run_blocking(|| with_library(match_marks)).await
}

#[tauri::command]
pub async fn storage_match_note(
    openid: String,
    match_id: String,
    note: String,
) -> Result<MatchMarkEntry> {
    crate::run_blocking(move || with_library(|conn| edit_match_note(conn, &openid, &match_id, &note)))
        .await
}

#[tauri::command]
pub async fn storage_match_favorite(
    openid: String,
    match_id: String,
    favorite: bool,
    cascade_videos: bool,
) -> Result<MatchFavoriteReport> {
    crate::run_blocking(move || {
        with_library(|conn| set_match_favorite(conn, &openid, &match_id, favorite, cascade_videos))
    })
    .await
}

#[tauri::command]
pub async fn storage_note(id: String, note: String, path: Option<String>) -> Result<()> {
    crate::run_blocking(move || with_library(|conn| edit_note(conn, &id, &note, path.as_deref())))
        .await
}

#[tauri::command]
pub async fn storage_item_by_path(path: String) -> Result<Item> {
    crate::run_blocking(move || with_library(|conn| item_by_path(conn, &path))).await
}

#[tauri::command]
pub async fn storage_toggle_favorite(path: String, favorite: bool) -> Result<Item> {
    crate::run_blocking(move || with_library(|conn| toggle_favorite(conn, &path, favorite))).await
}

#[tauri::command]
pub async fn storage_scan_duplicates(app: tauri::AppHandle) -> Result<DuplicateScanReport> {
    let gen = DUP_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    DUP_CANCEL.store(false, Ordering::Release);
    crate::run_blocking(move || {
        // 先在短锁内读取活跃清单快照，避免耗时的磁盘流式哈希长时间阻塞资料库扫描或标记保存
        let entries = with_library(active)?;
        let report = duplicates::scan(
            entries,
            || DUP_CANCEL.load(Ordering::Acquire) || DUP_GEN.load(Ordering::Acquire) != gen,
            |progress| {
                let _ = app.emit("wui://storage-dup-progress", progress);
            },
        );
        Ok(report)
    })
    .await
}

#[tauri::command]
pub fn storage_cancel_duplicates() {
    DUP_CANCEL.store(true, Ordering::Release);
}

#[tauri::command]
pub async fn storage_days(days: Option<i64>) -> Result<i64> {
    crate::run_blocking(move || {
        with_library(|conn| {
            if let Some(value) = days {
                set_days(conn, value)?;
            }
            retention(conn)
        })
    })
    .await
}

#[tauri::command]
pub async fn storage_apply(
    app: tauri::AppHandle,
    action: Action,
    ids: Vec<String>,
    confirmed_favorites: Option<HashSet<String>>,
) -> Result<Report> {
    CANCEL.store(false, Ordering::Release);
    crate::run_blocking(move || {
        with_library(|conn| {
            apply(
                conn,
                action,
                ids,
                &confirmed_favorites.unwrap_or_default(),
                |i| {
                    if i % 5 == 0 {
                        let _ = app.emit("wui://storage-progress", i);
                    }
                    !CANCEL.load(Ordering::Acquire)
                },
            )
        })
    })
    .await
}

#[tauri::command]
pub fn storage_cancel() {
    CANCEL.store(true, Ordering::Release);
}

#[tauri::command]
pub async fn storage_preview(app: tauri::AppHandle, id: Option<String>) -> Result<String> {
    crate::run_blocking(move || {
        let mut preview = PREVIEW.lock().map_err(|_| "预览不可用")?;
        *preview = None;
        let Some(id) = id else {
            return Ok(String::new());
        };
        with_library(|conn| {
            let (_, e) = records(conn, true)?
                .into_iter()
                .find(|(state, e)| state == "stored" && e.item.id == id)
                .ok_or("回收记录不存在")?;
            let path = files::stored(&e.original, &id, false)?;
            let checked = files::checked(&path, false, Some(&e.identity))?;
            let path = path
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_owned();
            app.asset_protocol_scope()
                .allow_file(&path)
                .map_err(|_| "无法预览该视频")?;
            *preview = Some(checked.file);
            Ok(path)
        })
    })
    .await
}

pub fn start(app: tauri::AppHandle) {
    std::thread::spawn(move || loop {
        match with_library(|conn| expire(conn, now_ms())) {
            Ok(n) if n > 0 => {
                let _ = app.emit("wui://storage-expired", n);
            }
            Err(e) => crate::app_log::write(crate::app_log::LogLevel::Warn, "storage", e),
            _ => (),
        }
        std::thread::sleep(std::time::Duration::from_secs(3600));
    });
}
