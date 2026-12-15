use super::*;
use std::fs;
use uuid::Uuid;

// Only generated files below a unique temporary directory. No user catalog.
struct Fixture {
    conn: Connection,
    root: PathBuf,
    path: PathBuf,
    account: String,
    game: String,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
impl Fixture {
    fn new() -> Self {
        let conn = db::open_memory_for_test().unwrap();
        db::migrate(&conn).unwrap();
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir_all(&root).unwrap();
        let path = root.join("片段 01.mp4");
        fs::write(&path, b"fixture video").unwrap();
        let account = Uuid::new_v4().to_string();
        let game = Uuid::new_v4().to_string();
        let json = serde_json::json!({"matches_id":game,"openID":account,"matches_time":10,
            "videos":[{"video_id":Uuid::new_v4().to_string(),"video_src":path,"video_type":"死亡集锦","video_duration":12500}]});
        conn.execute("INSERT INTO accounts(openid,source_id,source_path,last_seen_at) VALUES(?1,'aclos_wonderfuldb','fixture',1)",[&account]).unwrap();
        conn.execute("INSERT INTO matches(id,source_id,source_match_id,openid,matches_time,stats_json,raw_json,last_seen_at)
            VALUES(?1,'aclos_wonderfuldb',?1,?2,10,'{}',?3,1)",params![game,account,json.to_string()]).unwrap();
        conn.execute(
            "INSERT INTO videos(id,match_id,source_id,source_video_id,path,last_seen_at)
            VALUES(?1,?1,'aclos_wonderfuldb',?1,?2,1)",
            params![game, path.to_str()],
        )
        .unwrap();
        Self {
            conn,
            root,
            path,
            account,
            game,
        }
    }
    fn item(&self) -> Item {
        inventory(&self.conn)
            .unwrap()
            .items
            .into_iter()
            .next()
            .unwrap()
    }
    fn act(&self, action: Action, id: &str) -> Report {
        apply(
            &self.conn,
            action,
            vec![id.to_owned()],
            &HashSet::new(),
            |_| true,
        )
        .unwrap()
    }
    fn trash(&self) -> Entry {
        let report = self.act(Action::Trash, &self.item().id);
        assert_eq!(report.done, 1, "{:?}", report.failures);
        assert_eq!(report.bytes, 13);
        assert!(!self.path.exists());
        records(&self.conn, true).unwrap().pop().unwrap().1
    }
    fn empty(&self) {
        let view = db::load_library_view(&self.conn, "").unwrap();
        assert!(view.matches[0].videos.is_empty());
        assert_eq!(view.matches[0].extras["wui_cleared"], true);
        let m = db::load_match_rounds(&self.conn, &self.account, &self.game).unwrap();
        assert!(m.videos.is_empty());
    }
}

#[test]
fn bin_duration_and_legacy_entries() {
    let f = Fixture::new();
    let e = f.trash();
    assert_eq!(e.item.refs[0].duration_ms, 12500);
    let mut raw = serde_json::to_value(&e).unwrap();
    assert!(raw["item"]["refs"][0]
        .as_object_mut()
        .unwrap()
        .remove("durationMs")
        .is_some());
    f.conn
        .execute("UPDATE video_trash SET entry=?1", [raw.to_string()])
        .unwrap();
    assert_eq!(f.item().refs[0].duration_ms, 0);
    assert_eq!(f.act(Action::Restore, &e.item.id).done, 1);
    assert_eq!(f.item().refs[0].duration_ms, 12500);
}

#[test]
fn restore_round_trip_and_rescan_overlay() {
    let f = Fixture::new();
    let e = f.trash();
    f.empty();
    db::migrate(&f.conn).unwrap();
    f.empty();
    let bin = files::stored(&e.original, &e.item.id, false).unwrap();
    assert_eq!(fs::read(&bin).unwrap(), b"fixture video");
    assert!(!db::is_library_video_path(&f.conn, bin.to_str().unwrap()).unwrap());
    assert_eq!(f.act(Action::Restore, &e.item.id).done, 1);
    assert_eq!(fs::read(&f.path).unwrap(), b"fixture video");
    assert!(!has_trash(&f.conn).unwrap());
    assert_eq!(f.item().deleted_at, 0);
}

#[test]
fn purge_only_after_deadline_and_skip_playing() {
    let f = Fixture::new();
    assert!(set_days(&f.conn, 1).is_err());
    let e = f.trash();
    let deadline = e.item.deleted_at + 7 * DAY;
    set_days(&f.conn, 30).unwrap();
    assert_eq!(expire(&f.conn, deadline - 1).unwrap(), 0);
    let bin = files::stored(&e.original, &e.item.id, false).unwrap();
    let preview = fs::File::open(&bin).unwrap();
    assert_eq!(expire(&f.conn, deadline).unwrap(), 0);
    drop(preview);
    assert_eq!(expire(&f.conn, deadline).unwrap(), 1);
    assert!(!bin.exists());
    f.empty();
    assert!(inventory(&f.conn).unwrap().items.is_empty());
    assert_eq!(expire(&f.conn, deadline).unwrap(), 0);
}

#[test]
fn collision_and_replacement_are_never_overwritten_or_purged() {
    let f = Fixture::new();
    set_days(&f.conn, 30).unwrap();
    let e = f.trash();
    assert_eq!(e.item.expires_at - e.item.deleted_at, 30 * DAY);
    fs::write(&f.path, b"new").unwrap();
    assert_eq!(f.act(Action::Restore, &e.item.id).done, 0);
    assert_eq!(fs::read(&f.path).unwrap(), b"new");
    let bin = files::stored(&e.original, &e.item.id, false).unwrap();
    fs::write(&bin, b"other").unwrap();
    assert_eq!(f.act(Action::Purge, &e.item.id).done, 0);
    assert_eq!(expire(&f.conn, e.item.expires_at).unwrap(), 0);
    assert_eq!(fs::read(&bin).unwrap(), b"other");
}

#[test]
fn stale_unregistered_busy_and_favorite_protection() {
    let f = Fixture::new();
    let id = f.item().id;
    assert_eq!(f.act(Action::Trash, f.path.to_str().unwrap()).done, 0);
    assert_eq!(f.act(Action::Favorite, &id).done, 1);
    assert!(f.item().favorite);
    assert_eq!(f.act(Action::Trash, &id).done, 0);
    assert_eq!(f.act(Action::Unfavorite, &id).done, 1);
    let handle = fs::File::open(&f.path).unwrap();
    assert_eq!(f.act(Action::Trash, &id).done, 0);
    drop(handle);
    fs::write(&f.path, b"replacement").unwrap();
    assert_eq!(f.act(Action::Trash, &id).done, 0);
    f.conn.execute("DELETE FROM videos", []).unwrap();
    assert_eq!(f.act(Action::Trash, &f.item().id).done, 0);
    assert!(f.path.exists());
}

#[test]
fn interrupted_transitions_batch_and_permanent_delete() {
    let f = Fixture::new();
    let id = f.item().id;
    let report = apply(
        &f.conn,
        Action::Trash,
        vec![String::new(), id.clone(), id],
        &HashSet::new(),
        |i| i < 2,
    )
    .unwrap();
    assert!(report.cancelled);
    assert_eq!((report.done, report.failures.len()), (1, 1));
    let item = f.item();
    for state in ["moving", "restoring", "purging"] {
        transition(&f.conn, &item.id, "stored", state).unwrap();
        recover(&f.conn).unwrap();
        assert!(f.item().problem.is_none());
    }
    assert_eq!(f.act(Action::Purge, &item.id).done, 1);
    f.empty();
}

#[test]
fn rejects_links_protected_folders_and_unsafe_extensions() {
    let f = Fixture::new();
    fs::create_dir(f.root.join("ACLOS")).unwrap();
    let link = f.root.join("copy.mp4");
    fs::hard_link(&f.path, &link).unwrap();
    assert!(f.item().problem.is_some());
    assert_eq!(f.act(Action::Trash, &f.item().id).done, 0);
    for file in [
        "WonderfulDb/a.mp4",
        "ACLOS/a.mp4",
        "../clip.mp4",
        "a.exe",
        "a.exe:bad.mp4",
        ".WonderfulUI-Recycle/a.mp4",
    ] {
        assert!(files::resolve(&f.root.join(file)).is_err());
    }
    assert!(files::resolve(Path::new("relative.mp4")).is_err());
}

#[test]
fn upgrade_and_reopen_keep_favorites_and_journal() {
    let f = Fixture::new();
    let file = f.root.join("library.db");
    {
        let conn = Connection::open(&file).unwrap();
        db::migrate(&conn).unwrap();
        conn.execute_batch("DROP TABLE video_trash; DROP TABLE video_favorites;")
            .unwrap();
        db::migrate(&conn).unwrap();
        set_days(&conn, 30).unwrap();
        conn.execute(
            "INSERT INTO video_favorites VALUES(?1)",
            [Uuid::new_v4().to_string()],
        )
        .unwrap();
        let e = f.trash();
        conn.execute(
            "INSERT INTO video_trash VALUES(?1,'moving',?2,?3)",
            params![
                e.item.id,
                serde_json::to_string(&e).unwrap(),
                e.item.expires_at
            ],
        )
        .unwrap();
    }
    let conn = Connection::open(&file).unwrap();
    db::migrate(&conn).unwrap();
    recover(&conn).unwrap();
    assert_eq!(records(&conn, true).unwrap()[0].0, "stored");
    assert_eq!(retention(&conn).unwrap(), 30);
    assert_eq!(
        conn.query_row("SELECT count(*) FROM video_favorites", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn grouped_references_are_one_file_and_partial_batches_continue() {
    let f = Fixture::new();
    let second = f.root.join("second.mp4");
    fs::write(&second, b"clip").unwrap();
    let json = serde_json::json!({"matches_id":f.game,"openID":f.account,"matches_time":10,
        "videos":[{"video_id":Uuid::new_v4().to_string(),"video_src":f.path},
                  {"video_id":Uuid::new_v4().to_string(),"video_src":f.path},
                  {"video_id":Uuid::new_v4().to_string(),"video_src":second}]});
    f.conn
        .execute("UPDATE matches SET raw_json=?1", [json.to_string()])
        .unwrap();
    f.conn
        .execute(
            "INSERT INTO videos(id,match_id,source_id,source_video_id,path,last_seen_at)
        VALUES(?1,?2,'aclos_wonderfuldb',?1,?3,1)",
            params![Uuid::new_v4().to_string(), f.game, second.to_str()],
        )
        .unwrap();
    let mut items = inventory(&f.conn).unwrap().items;
    assert_eq!(items.len(), 2);
    items.sort_by_key(|i| i.refs.len());
    assert_eq!(items[1].refs.len(), 2);
    let _busy = fs::File::open(&second).unwrap();
    let result = apply(
        &f.conn,
        Action::Trash,
        items.into_iter().map(|i| i.id).collect(),
        &HashSet::new(),
        |_| true,
    )
    .unwrap();
    assert_eq!((result.done, result.failures.len()), (1, 1));
    assert!(second.exists() && !f.path.exists());
    let view = db::load_library_view(&f.conn, "").unwrap();
    assert_eq!(view.matches[0].videos.len(), 1);
    assert!(view.matches[0].extras.get("wui_cleared").is_none());
}

#[test]
fn relocated_recording_junction_uses_only_external_folder() {
    let f = Fixture::new();
    let directory = f.root.join("ACLOS");
    fs::create_dir(&directory).unwrap();
    let physical = f.root.join("media");
    fs::create_dir(&physical).unwrap();
    let junction = directory.join("recordings");
    // Synthetic directory link, under the disposable fixture only.
    let status = std::process::Command::new("powershell.exe")
        .args(["-NoProfile","-NonInteractive","-Command",
            "New-Item -ItemType Junction -Path $env:TEST_LINK -Target $env:TEST_TARGET -ErrorAction Stop | Out-Null"])
        .env("TEST_LINK",&junction).env("TEST_TARGET",&physical).status().unwrap();
    assert!(status.success());
    let path = junction.join(f.path.file_name().unwrap());
    fs::rename(&f.path, physical.join(f.path.file_name().unwrap())).unwrap();
    assert_eq!(
        files::resolve(&path).unwrap(),
        files::resolve(&physical.join(f.path.file_name().unwrap())).unwrap()
    );
    let json = serde_json::json!({"matches_id":f.game,"openID":f.account,"matches_time":10,
        "videos":[{"video_id":Uuid::new_v4().to_string(),"video_src":path}]});
    f.conn
        .execute("UPDATE matches SET raw_json=?1", [json.to_string()])
        .unwrap();
    f.conn
        .execute("UPDATE videos SET path=?1", [path.to_str()])
        .unwrap();
    let item = f.item();
    let report = f.act(Action::Trash, &item.id);
    assert_eq!(report.done, 1, "{:?}", report.failures);
    assert_eq!(f.act(Action::Restore, &f.item().id).done, 1);
    assert_eq!(fs::read(path).unwrap(), b"fixture video");
    assert!(junction.is_dir());
}

#[test]
fn confirmed_favorite_and_note_round_trip_and_purge() {
    let f = Fixture::new();
    let id = f.item().id;
    assert!(edit_note(&f.conn, "unknown", "test").is_err());
    assert!(edit_note(&f.conn, &id, &"字".repeat(501)).is_err());
    edit_note(&f.conn, &id, "  测试备注  ").unwrap();
    assert_eq!(f.item().note, "测试备注");
    let current = marks(&f.conn).unwrap();
    let mark = &current[f.path.to_str().unwrap()];
    assert_eq!(mark.note, "测试备注");
    assert!(!mark.favorite);
    assert_eq!(f.act(Action::Favorite, &id).done, 1);
    let wrong = HashSet::from([String::new()]);
    assert_eq!(
        apply(&f.conn, Action::Trash, vec![id.clone()], &wrong, |_| true)
            .unwrap()
            .done,
        0
    );
    assert!(f.path.exists());
    let report = apply(
        &f.conn,
        Action::Trash,
        vec![id.clone(), String::new()],
        &HashSet::from([id]),
        |_| true,
    )
    .unwrap();
    assert_eq!((report.done, report.failures.len()), (1, 1));
    let bin = f.item();
    assert_eq!(report.moved_ids, vec![bin.id.clone()]);
    assert!(bin.favorite);
    assert!(marks(&f.conn).unwrap().is_empty());
    assert_eq!(bin.note, "测试备注");
    edit_note(&f.conn, &bin.id, "新备注").unwrap();
    assert_eq!(f.act(Action::Restore, &bin.id).done, 1);
    let restored = f.item();
    assert!(restored.favorite);
    assert_eq!(restored.note, "新备注");
    assert_eq!(f.act(Action::Unfavorite, &restored.id).done, 1);
    edit_note(&f.conn, &restored.id, "").unwrap();
    assert!(f.item().note.is_empty());
    edit_note(&f.conn, &restored.id, "清除备注").unwrap();
    let e = f.trash();
    assert_eq!(f.act(Action::Purge, &e.item.id).done, 1);
    let raw: String = f
        .conn
        .query_row("SELECT entry FROM video_trash", [], |r| r.get(0))
        .unwrap();
    assert!(!raw.contains("清除备注"));
    assert_eq!(
        f.conn
            .query_row("SELECT count(*) FROM video_notes", [], |r| r
                .get::<_, usize>(0))
            .unwrap(),
        0
    );
}

#[test]
fn expired_favorite_does_not_erase_replacement_marks() {
    let f = Fixture::new();
    let id = f.item().id;
    f.act(Action::Favorite, &id);
    edit_note(&f.conn, &id, "old").unwrap();
    let moved = apply(
        &f.conn,
        Action::Trash,
        vec![id.clone()],
        &HashSet::from([id]),
        |_| true,
    )
    .unwrap();
    assert_eq!(moved.done, 1);
    fs::write(&f.path, b"replacement fixture").unwrap();
    let replacement = active(&f.conn).unwrap().pop().unwrap().item;
    assert!(!replacement.favorite && replacement.note.is_empty());
    edit_note(&f.conn, &replacement.id, "new").unwrap();
    f.act(Action::Favorite, &replacement.id);
    assert_eq!(expire(&f.conn, i64::MAX).unwrap(), 1);
    assert!(f.item().favorite);
    assert_eq!(f.item().note, "new");
    assert_eq!(fs::read(&f.path).unwrap(), b"replacement fixture");
}
