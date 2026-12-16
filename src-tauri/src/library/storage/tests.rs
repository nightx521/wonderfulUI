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
    assert!(edit_note(&f.conn, "unknown", "test", None).is_err());
    assert!(edit_note(&f.conn, &id, &"字".repeat(501), None).is_err());
    edit_note(&f.conn, &id, "  测试备注  ", Some(f.path.to_str().unwrap())).unwrap();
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
    edit_note(&f.conn, &bin.id, "新备注", None).unwrap();
    assert_eq!(f.act(Action::Restore, &bin.id).done, 1);
    let restored = f.item();
    assert!(restored.favorite);
    assert_eq!(restored.note, "新备注");
    assert_eq!(f.act(Action::Unfavorite, &restored.id).done, 1);
    edit_note(&f.conn, &restored.id, "", Some(f.path.to_str().unwrap())).unwrap();
    assert!(f.item().note.is_empty());
    edit_note(&f.conn, &restored.id, "清除备注", None).unwrap();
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
    edit_note(&f.conn, &id, "old", None).unwrap();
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
    edit_note(&f.conn, &replacement.id, "new", Some(f.path.to_str().unwrap())).unwrap();
    f.act(Action::Favorite, &replacement.id);
    assert_eq!(expire(&f.conn, i64::MAX).unwrap(), 1);
    assert!(f.item().favorite);
    assert_eq!(f.item().note, "new");
    assert_eq!(fs::read(&f.path).unwrap(), b"replacement fixture");
}

#[test]
fn single_path_lookup_and_toggle_match_full_active() {
    let f = Fixture::new();
    let other_path = f.root.join("other.mp4");
    fs::write(&other_path, b"other clip").unwrap();
    let second_game = Uuid::new_v4().to_string();
    let json = serde_json::json!({
        "matches_id": second_game, "openID": f.account, "matches_time": 20,
        "map": {"map_name": "亚海悬城"},
        "videos": [
            {"video_id": "v-shared", "video_type": "四杀时刻", "video_src": f.path},
            {"video_id": "v-other", "video_type": "三杀时刻", "video_src": other_path}
        ]
    });
    f.conn
        .execute(
            "INSERT INTO matches(id,source_id,source_match_id,openid,matches_time,stats_json,raw_json,last_seen_at) VALUES(?1,'s',?1,?2,20,'{}',?3,1)",
            params![second_game, f.account, json.to_string()],
        )
        .unwrap();
    f.conn
        .execute(
            "INSERT INTO videos(id,match_id,source_id,source_video_id,path,last_seen_at) VALUES('v-shared',?1,'s','v-shared',?2,1), ('v-other',?1,'s','v-other',?3,1)",
            params![second_game, f.path.to_string_lossy(), other_path.to_string_lossy()],
        )
        .unwrap();

    // 未登记路径必须被拒绝
    let unregistered = f.root.join("unregistered.mp4");
    fs::write(&unregistered, b"nope").unwrap();
    assert!(item_by_path(&f.conn, unregistered.to_str().unwrap()).is_err());
    assert!(toggle_favorite(&f.conn, unregistered.to_str().unwrap(), true).is_err());

    // 单路径查询与全量 active 逐字段一致（含多引用合并）
    let full = active(&f.conn)
        .unwrap()
        .into_iter()
        .find(|e| e.item.refs.len() == 2)
        .unwrap()
        .item;
    let fast = item_by_path(&f.conn, f.path.to_str().unwrap()).unwrap();
    assert_eq!(fast.id, full.id);
    assert_eq!(fast.bytes, full.bytes);
    assert_eq!(fast.refs.len(), 2);

    // 单路径收藏切换与单路径备注编辑
    let starred = toggle_favorite(&f.conn, f.path.to_str().unwrap(), true).unwrap();
    assert!(starred.favorite);
    edit_note(&f.conn, &starred.id, "单路径备注", Some(f.path.to_str().unwrap())).unwrap();
    let refreshed = item_by_path(&f.conn, f.path.to_str().unwrap()).unwrap();
    assert!(refreshed.favorite);
    assert_eq!(refreshed.note, "单路径备注");
    let unstarred = toggle_favorite(&f.conn, f.path.to_str().unwrap(), false).unwrap();
    assert!(!unstarred.favorite);
    assert_eq!(unstarred.note, "单路径备注");
}

#[test]
fn duplicate_scan_detects_exact_copies_and_ranks_keep_candidates() {
    let f = Fixture::new();
    let add_clip = |game_id: &str, vid: &str, time: i64, path: &Path| {
        let json = serde_json::json!({
            "matches_id": game_id, "openID": f.account, "matches_time": time,
            "map": {"map_name": "微风岛屿"},
            "videos": [{"video_id": vid, "video_type": "击杀集锦", "video_src": path, "video_duration": 12000}]
        });
        f.conn
            .execute(
                "INSERT INTO matches(id,source_id,source_match_id,openid,matches_time,stats_json,raw_json,last_seen_at) VALUES(?1,'s',?1,?2,?3,'{}',?4,1)",
                params![game_id, f.account, time, json.to_string()],
            )
            .unwrap();
        f.conn
            .execute(
                "INSERT INTO videos(id,match_id,source_id,source_video_id,path,last_seen_at) VALUES(?1,?2,'s',?1,?3,1)",
                params![vid, game_id, path.to_string_lossy()],
            )
            .unwrap();
    };

    // 1. 大于 192 KiB 的完全相同文件对（触发大小 -> 头中尾抽样 -> 全文件 SHA-256 三阶段）
    let mut big_payload = vec![0x5Au8; 320 * 1024];
    for (idx, b) in big_payload.iter_mut().enumerate() {
        *b = ((idx * 31) & 0xFF) as u8;
    }
    let big_a = f.root.join("big_a.mp4");
    let big_b = f.root.join("big_b.mp4");
    fs::write(&big_a, &big_payload).unwrap();
    fs::write(&big_b, &big_payload).unwrap();

    // 2. 与 big_payload 大小相同、头/中/尾各 64 KiB 完全相同，但非抽样位置相差 1 字节的“伪重复”文件
    let mut almost_same = big_payload.clone();
    almost_same[70 * 1024] ^= 0x01; // 落在头 64 KiB 与中间 64 KiB 之间的空隙！
    let big_diff = f.root.join("big_diff.mp4");
    fs::write(&big_diff, &almost_same).unwrap();

    // 3. 小于 192 KiB 的重复小文件对（小文件一步全哈希）
    let small_a = f.root.join("small_a.mp4");
    let small_b = f.root.join("small_b.mp4");
    fs::write(&small_a, b"exact small clip content").unwrap();
    fs::write(&small_b, b"exact small clip content").unwrap();

    // 4. 缺失文件（应计入 skipped，不参与重复分组）
    let missing = f.root.join("missing.mp4");

    add_clip(&Uuid::new_v4().to_string(), "v-big-a", 100, &big_a);
    add_clip(&Uuid::new_v4().to_string(), "v-big-b", 200, &big_b);
    add_clip(&Uuid::new_v4().to_string(), "v-big-diff", 300, &big_diff);
    add_clip(&Uuid::new_v4().to_string(), "v-small-a", 400, &small_a);
    add_clip(&Uuid::new_v4().to_string(), "v-small-b", 500, &small_b);
    add_clip(&Uuid::new_v4().to_string(), "v-missing", 600, &missing);

    // 收藏 big_b，验证推荐保留顺序把已收藏项排在第一位（尽管时间比 big_a 晚）
    toggle_favorite(&f.conn, big_b.to_str().unwrap(), true).unwrap();
    // 给 small_b 添加备注，验证有备注项排在无备注项之前
    let small_b_item = item_by_path(&f.conn, small_b.to_str().unwrap()).unwrap();
    edit_note(&f.conn, &small_b_item.id, "精彩四杀", Some(small_b.to_str().unwrap())).unwrap();

    let mut phases = Vec::new();
    let report = duplicates::scan(active(&f.conn).unwrap(), || false, |p| phases.push(p.phase));
    assert!(!report.cancelled);
    assert_eq!(report.groups.len(), 2, "only exact duplicates should be grouped");
    assert_eq!(report.duplicate_files, 2);
    assert_eq!(report.skipped_files, 1);
    assert!(phases.contains(&"size") && phases.contains(&"sample") && phases.contains(&"hash"));

    // 第一组应为可释放空间更大的 320 KiB 组，且 big_diff 未被误报
    let big_group = &report.groups[0];
    assert_eq!(big_group.bytes, (320 * 1024) as u64);
    assert_eq!(big_group.items.len(), 2);
    assert_eq!(big_group.items[0].name, "big_b.mp4");
    assert!(big_group.items[0].favorite);
    assert_eq!(big_group.items[1].name, "big_a.mp4");

    // 第二组为小文件组，有备注的 small_b 排首位
    let small_group = &report.groups[1];
    assert_eq!(small_group.items.len(), 2);
    assert_eq!(small_group.items[0].name, "small_b.mp4");
    assert_eq!(small_group.items[0].note, "精彩四杀");
    assert_eq!(small_group.items[1].name, "small_a.mp4");

    // 取消扫描立即中止且不修改任何文件
    let cancelled = duplicates::scan(active(&f.conn).unwrap(), || true, |_| {});
    assert!(cancelled.cancelled);
    assert!(big_a.exists() && big_b.exists() && big_diff.exists());

    // 将大文件组中的非保留副本（big_a）移入回收站后，再次扫描仅剩小文件重复组
    let trash_report = apply(
        &f.conn,
        Action::Trash,
        vec![big_group.items[1].id.clone()],
        &HashSet::new(),
        |_| true,
    )
    .unwrap();
    assert_eq!(trash_report.done, 1);
    let after = duplicates::scan(active(&f.conn).unwrap(), || false, |_| {});
    assert_eq!(after.groups.len(), 1);
    assert_eq!(after.groups[0].items[0].name, "small_b.mp4");
    assert!(big_b.exists());
}

#[test]
fn match_marks_note_favorite_cascade_and_shared_protection() {
    let f = Fixture::new();
    let clip2 = f.root.join("clip2.mp4");
    let missing = f.root.join("missing.mp4");
    fs::write(&clip2, b"second clip").unwrap();

    // 对局 2 包含 f.path（与对局 1 共用）、clip2（正常）和 missing（缺失文件）
    let game2 = Uuid::new_v4().to_string();
    let json2 = serde_json::json!({
        "matches_id": game2, "openID": f.account, "matches_time": 50,
        "map": {"map_name": "日落之城"},
        "videos": [
            {"video_id": "v-shared", "video_type": "击杀集锦", "video_src": f.path},
            {"video_id": "v-clip2", "video_type": "五杀时刻", "video_src": clip2},
            {"video_id": "v-missing", "video_type": "三杀时刻", "video_src": missing}
        ]
    });
    f.conn
        .execute(
            "INSERT INTO matches(id,source_id,source_match_id,openid,matches_time,stats_json,raw_json,last_seen_at) VALUES(?1,'s',?1,?2,50,'{}',?3,1)",
            params![game2, f.account, json2.to_string()],
        )
        .unwrap();
    f.conn
        .execute(
            "INSERT INTO videos(id,match_id,source_id,source_video_id,path,last_seen_at) VALUES('v-shared',?1,'s','v-shared',?2,1),('v-clip2',?1,'s','v-clip2',?3,1),('v-missing',?1,'s','v-missing',?4,1)",
            params![game2, f.path.to_string_lossy(), clip2.to_string_lossy(), missing.to_string_lossy()],
        )
        .unwrap();

    // 1. 对局备注长度校验与正常保存
    assert!(edit_match_note(&f.conn, &f.account, &game2, &"字".repeat(501)).is_err());
    assert!(edit_match_note(&f.conn, &f.account, "unknown-match", "hi").is_err());
    let saved_note = edit_match_note(&f.conn, &f.account, &game2, "  五排翻盘局 #高光  ").unwrap();
    assert_eq!(saved_note.note, "五排翻盘局 #高光");
    assert!(!saved_note.favorite);

    // 2. 收藏对局 2：自动收藏 2 个可用视频，跳过 1 个缺失视频，保留已有对局备注
    let fav_report = set_match_favorite(&f.conn, &f.account, &game2, true, true).unwrap();
    assert!(fav_report.mark.favorite);
    assert_eq!(fav_report.mark.note, "五排翻盘局 #高光");
    assert_eq!(fav_report.videos_updated, 2);
    assert_eq!(fav_report.videos_skipped, 1);
    let m_after_fav = marks(&f.conn).unwrap();
    assert!(m_after_fav[f.path.to_str().unwrap()].favorite);
    assert!(m_after_fav[clip2.to_str().unwrap()].favorite);

    // 3. 允许在已收藏对局里单独取消某条视频收藏，且保持对局收藏不变
    toggle_favorite(&f.conn, clip2.to_str().unwrap(), false).unwrap();
    let all_mm = match_marks(&f.conn).unwrap();
    assert_eq!(all_mm.len(), 1);
    assert!(all_mm[0].favorite);
    toggle_favorite(&f.conn, clip2.to_str().unwrap(), true).unwrap();

    // 4. 同时收藏对局 1（与对局 2 共用 f.path）
    set_match_favorite(&f.conn, &f.account, &f.game, true, true).unwrap();

    // 5. 取消收藏对局 2 且选择“仅取消对局收藏”：两个视频均保留收藏
    let only_match = set_match_favorite(&f.conn, &f.account, &game2, false, false).unwrap();
    assert!(!only_match.mark.favorite);
    assert_eq!(only_match.videos_updated, 0);
    assert!(marks(&f.conn).unwrap()[clip2.to_str().unwrap()].favorite);

    // 6. 重新收藏对局 2，再取消并选择“一并取消局内视频收藏”：
    //    clip2 被取消收藏，但 f.path 因为仍被已收藏的对局 1 引用而被保护跳过！
    set_match_favorite(&f.conn, &f.account, &game2, true, true).unwrap();
    let cascade_unfav = set_match_favorite(&f.conn, &f.account, &game2, false, true).unwrap();
    assert!(!cascade_unfav.mark.favorite);
    assert_eq!(cascade_unfav.videos_updated, 1);
    assert_eq!(cascade_unfav.videos_skipped, 1);
    let m_final = marks(&f.conn).unwrap();
    assert!(m_final[f.path.to_str().unwrap()].favorite);
    assert!(!m_final.contains_key(clip2.to_str().unwrap()));

    // 7. 清空对局 2 备注且未收藏后，空行应从 match_marks 清除
    edit_match_note(&f.conn, &f.account, &game2, "   ").unwrap();
    let remaining = match_marks(&f.conn).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].match_id, f.game);
}
