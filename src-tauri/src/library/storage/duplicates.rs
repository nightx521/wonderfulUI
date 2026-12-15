//! 精准重复视频检测：仅对已登记的可用本机普通录像，按文件大小初筛、头中尾抽样、全文件流式 SHA-256 逐字节校验。
//! 全程只读，绝不修改、移动或删除任何文件。
use super::{files, Entry, Item};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

const SAMPLE_CHUNK: u64 = 64 * 1024;
const STREAM_CHUNK: usize = 256 * 1024;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupProgress {
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub hash: String,
    pub bytes: u64,
    pub reclaimable_bytes: u64,
    pub items: Vec<Item>,
}

#[derive(Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateScanReport {
    pub groups: Vec<DuplicateGroup>,
    pub scanned_files: usize,
    pub hashed_files: usize,
    pub skipped_files: usize,
    pub duplicate_files: usize,
    pub reclaimable_bytes: u64,
    pub cancelled: bool,
}

enum HashOutcome {
    Done(String),
    Cancelled,
    Skipped,
}

/// 读取文件头/中/尾各 64 KiB 计算快速指纹；小于等于 192 KiB 时直接完整计算 SHA-256。
fn sample_or_full_hash(
    entry: &Entry,
    is_cancelled: &impl Fn() -> bool,
) -> (HashOutcome, bool) {
    if is_cancelled() {
        return (HashOutcome::Cancelled, false);
    }
    let bytes = entry.item.bytes;
    if bytes <= SAMPLE_CHUNK * 3 {
        return (full_hash(entry, is_cancelled), true);
    }
    let Ok(mut checked) = files::checked(&entry.original, false, Some(&entry.identity)) else {
        return (HashOutcome::Skipped, false);
    };
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; SAMPLE_CHUNK as usize];
    let offsets = [0u64, bytes / 2 - SAMPLE_CHUNK / 2, bytes - SAMPLE_CHUNK];
    for offset in offsets {
        if is_cancelled() {
            return (HashOutcome::Cancelled, false);
        }
        if checked.file.seek(SeekFrom::Start(offset)).is_err()
            || checked.file.read_exact(&mut buf).is_err()
        {
            return (HashOutcome::Skipped, false);
        }
        hasher.update(&buf);
    }
    if files::identity_of(&checked.file).ok().as_deref() != Some(entry.identity.as_str()) {
        return (HashOutcome::Skipped, false);
    }
    (HashOutcome::Done(format!("{:x}", hasher.finalize())), false)
}

/// 以 256 KiB 分块流式计算完整文件 SHA-256，并在读取前后校验文件身份与总字节数一致。
fn full_hash(entry: &Entry, is_cancelled: &impl Fn() -> bool) -> HashOutcome {
    if is_cancelled() {
        return HashOutcome::Cancelled;
    }
    let Ok(mut checked) = files::checked(&entry.original, false, Some(&entry.identity)) else {
        return HashOutcome::Skipped;
    };
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; STREAM_CHUNK];
    let mut total = 0u64;
    loop {
        if is_cancelled() {
            return HashOutcome::Cancelled;
        }
        let Ok(read) = checked.file.read(&mut buf) else {
            return HashOutcome::Skipped;
        };
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > entry.item.bytes {
            return HashOutcome::Skipped;
        }
        hasher.update(&buf[..read]);
    }
    if total != entry.item.bytes {
        return HashOutcome::Skipped;
    }
    if files::identity_of(&checked.file).ok().as_deref() != Some(entry.identity.as_str()) {
        return HashOutcome::Skipped;
    }
    HashOutcome::Done(format!("{:x}", hasher.finalize()))
}

/// 为组内重复副本计算推荐保留排序键（值越小越优先保留）。
fn keep_sort_key(item: &Item) -> (bool, bool, std::cmp::Reverse<usize>, bool, i64, String) {
    let has_local = item.refs.iter().any(|r| !r.match_id.starts_with("history:"));
    let earliest = item
        .refs
        .iter()
        .map(|r| r.time)
        .filter(|&t| t > 0)
        .min()
        .unwrap_or(i64::MAX);
    (
        !item.favorite,
        item.note.is_empty(),
        std::cmp::Reverse(item.refs.len()),
        !has_local,
        earliest,
        item.id.clone(),
    )
}

/// 执行三阶段精准重复视频检测。
pub(super) fn scan(
    entries: Vec<Entry>,
    is_cancelled: impl Fn() -> bool,
    mut on_progress: impl FnMut(DupProgress),
) -> DuplicateScanReport {
    let mut report = DuplicateScanReport::default();
    let mut by_size: HashMap<u64, Vec<Entry>> = HashMap::new();
    for entry in entries {
        if entry.item.problem.is_some()
            || entry.item.bytes == 0
            || entry.original.as_os_str().is_empty()
        {
            report.skipped_files += 1;
            continue;
        }
        report.scanned_files += 1;
        by_size.entry(entry.item.bytes).or_default().push(entry);
    }

    let size_candidates: Vec<Entry> = by_size
        .into_values()
        .filter(|group| group.len() >= 2)
        .flatten()
        .collect();
    on_progress(DupProgress {
        phase: "size",
        done: size_candidates.len(),
        total: size_candidates.len(),
    });
    if size_candidates.is_empty() {
        return report;
    }

    // 阶段 2：头/中/尾快速指纹抽样（小文件直接一步出完整 SHA-256）
    let sample_total = size_candidates.len();
    let mut partial_buckets: HashMap<(u64, String), Vec<(Entry, Option<String>)>> = HashMap::new();
    for (index, entry) in size_candidates.into_iter().enumerate() {
        let (outcome, is_full) = sample_or_full_hash(&entry, &is_cancelled);
        match outcome {
            HashOutcome::Done(hash) => {
                report.hashed_files += 1;
                let bytes = entry.item.bytes;
                let confirmed = if is_full { Some(hash.clone()) } else { None };
                partial_buckets
                    .entry((bytes, hash))
                    .or_default()
                    .push((entry, confirmed));
            }
            HashOutcome::Skipped => {
                report.skipped_files += 1;
            }
            HashOutcome::Cancelled => {
                report.cancelled = true;
                break;
            }
        }
        on_progress(DupProgress {
            phase: "sample",
            done: index + 1,
            total: sample_total,
        });
    }

    // 阶段 3：对通过抽样的候选组执行全文件逐字节 SHA-256 校验
    let mut full_buckets: HashMap<(u64, String), Vec<Item>> = HashMap::new();
    let mut need_full: Vec<Entry> = Vec::new();
    for ((bytes, _), group) in partial_buckets {
        if group.len() < 2 {
            continue;
        }
        for (entry, already_full) in group {
            if let Some(hash) = already_full {
                full_buckets.entry((bytes, hash)).or_default().push(entry.item);
            } else {
                need_full.push(entry);
            }
        }
    }

    if !report.cancelled && !need_full.is_empty() {
        let hash_total = need_full.len();
        for (index, entry) in need_full.into_iter().enumerate() {
            match full_hash(&entry, &is_cancelled) {
                HashOutcome::Done(hash) => {
                    full_buckets
                        .entry((entry.item.bytes, hash))
                        .or_default()
                        .push(entry.item);
                }
                HashOutcome::Skipped => {
                    report.skipped_files += 1;
                }
                HashOutcome::Cancelled => {
                    report.cancelled = true;
                    break;
                }
            }
            on_progress(DupProgress {
                phase: "hash",
                done: index + 1,
                total: hash_total,
            });
        }
    }

    // 汇总最终完全一致的重复组
    let mut groups: Vec<DuplicateGroup> = full_buckets
        .into_iter()
        .filter_map(|((bytes, hash), mut items)| {
            if items.len() < 2 {
                return None;
            }
            items.sort_by_key(keep_sort_key);
            let reclaimable_bytes = bytes.saturating_mul((items.len() - 1) as u64);
            Some(DuplicateGroup {
                hash,
                bytes,
                reclaimable_bytes,
                items,
            })
        })
        .collect();
    groups.sort_by(|a, b| {
        b.reclaimable_bytes
            .cmp(&a.reclaimable_bytes)
            .then_with(|| b.bytes.cmp(&a.bytes))
            .then_with(|| a.hash.cmp(&b.hash))
    });
    report.duplicate_files = groups.iter().map(|g| g.items.len() - 1).sum();
    report.reclaimable_bytes = groups
        .iter()
        .fold(0u64, |acc, g| acc.saturating_add(g.reclaimable_bytes));
    report.groups = groups;
    report
}
