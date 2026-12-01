use super::events::parse_acl_local_time_ms;
use crate::parser::model::MatchRecord;
use crate::parser::settlement::{shot_key, Settlement};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

const MIN_SHARED_SHOTS: usize = 3;
const MIN_SHARED_ROUNDS: usize = 2;
const MAX_SETTLEMENT_DELAY_MS: i64 = 120_000;

/// Recover a restarted recording before the scanner quarantines missing IDs.
/// Only the canonical record reaches the normal index and event pipeline.
pub(super) fn reconcile(
    conn: Option<&Connection>,
    openid: &str,
    matches: &mut Vec<MatchRecord>,
    settlements: &BTreeMap<String, Settlement>,
) -> rusqlite::Result<()> {
    if settlements.is_empty() {
        return Ok(());
    }
    let targets = plan_merges(conn, openid, matches, settlements)?;
    let mut merged = HashSet::new();
    for (target, (fragment, end_time)) in targets {
        if let Some(tier) = resumed_tier(&matches[target], &matches[fragment]) {
            matches[target].extras.insert("tier".into(), tier);
        }
        let videos = std::mem::take(&mut matches[fragment].videos);
        matches[target].videos.extend(videos);
        matches[target].game_end_time = end_time;
        merged.insert(fragment);
    }

    let mut index = 0;
    matches.retain_mut(|record| {
        let keep = !merged.contains(&index);
        index += 1;
        if keep && (record.open_id.is_empty() || record.open_id == openid) {
            if let Some(settlement) = settlements.get(&record.matches_id) {
                settlement.fill_missing(&mut record.stats);
            }
        }
        keep
    });
    Ok(())
}

fn resumed_tier(target: &MatchRecord, fragment: &MatchRecord) -> Option<Value> {
    if !target.mode.trim().eq_ignore_ascii_case("competitive") {
        return None;
    }
    let resumed = fragment.extras.get("tier")?;
    let resumed_before = rank_code(&resumed["tier_before"])?;
    let resumed_after = rank_code(&resumed["tier_after"])?;
    let mut tier = target
        .extras
        .get("tier")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let before = tier.get("tier_before").and_then(rank_code);
    let after = tier.get("tier_after").and_then(rank_code);
    // Preserve the original starting rank and any already recorded transition.
    if before.is_some_and(|code| code != resumed_before)
        || before
            .zip(after)
            .is_some_and(|(before, after)| before != after)
    {
        return None;
    }
    tier.insert(
        "tier_before".into(),
        Value::from(before.unwrap_or(resumed_before)),
    );
    tier.insert("tier_after".into(), Value::from(resumed_after));
    Some(Value::Object(tier))
}

fn rank_code(value: &Value) -> Option<u32> {
    let code = value.as_u64().or_else(|| {
        let text = value.as_str()?.trim();
        text.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| text.parse().ok())
            .flatten()
    })?;
    // 0 is an explicit unranked state. The active ranks occupy 3 through 27.
    matches!(code, 0 | 3..=27).then_some(code as u32)
}

fn plan_merges(
    conn: Option<&Connection>,
    openid: &str,
    matches: &[MatchRecord],
    settlements: &BTreeMap<String, Settlement>,
) -> rusqlite::Result<HashMap<usize, (usize, String)>> {
    let mut targets = HashMap::new();
    let fragments: Vec<_> = matches
        .iter()
        .enumerate()
        .filter(|(_, record)| {
            record.matches_id.trim().is_empty()
                && (record.open_id.is_empty() || record.open_id == openid)
                && !record.videos.is_empty()
                && record
                    .videos
                    .iter()
                    .all(|video| video.video_type.trim() != "战技测试")
        })
        .collect();
    if fragments.is_empty() {
        return Ok(targets);
    }

    let mut match_indices = HashMap::new();
    let mut video_claims = HashMap::new();
    for (index, record) in matches.iter().enumerate() {
        match_indices
            .entry(record.matches_id.as_str())
            .and_modify(|owner| *owner = None)
            .or_insert(Some(index));
        for video in &record.videos {
            *video_claims
                .entry(video.video_id.as_str())
                .or_insert(0usize) += 1;
        }
    }
    let mut shot_owners = HashMap::new();
    for (id, settlement) in settlements {
        for shot in &settlement.shots {
            shot_owners
                .entry(shot.as_str())
                .and_modify(|owner| *owner = None)
                .or_insert(Some(id.as_str()));
        }
    }

    let mut video_owner = conn
        .map(|conn| conn.prepare("SELECT match_id FROM videos WHERE id = ?1"))
        .transpose()?;
    let mut ambiguous = HashSet::new();
    for (index, fragment) in fragments {
        let Some((id, times)) = match_fragment_shots(openid, fragment, &shot_owners) else {
            continue;
        };
        let Some(&Some(target_index)) = match_indices.get(id) else {
            continue;
        };
        let target = &matches[target_index];
        let settlement = &settlements[id];
        let Some(end_time) = confirmed_end_time(openid, target, fragment, settlement, times) else {
            continue;
        };

        // An uncertain fragment must never make the valid target fail validation.
        let mut conflict = false;
        for video in &fragment.videos {
            if video.video_id.trim().is_empty()
                || video.video_src.trim().is_empty()
                || video_claims[video.video_id.as_str()] != 1
            {
                conflict = true;
                break;
            }
            if let Some(query) = video_owner.as_mut() {
                let indexed_owner: Option<String> = query
                    .query_row([&video.video_id], |row| row.get(0))
                    .optional()?;
                if indexed_owner.is_some_and(|owner| owner != id) {
                    conflict = true;
                    break;
                }
            }
        }
        if !conflict
            && targets
                .insert(target_index, (index, end_time.to_owned()))
                .is_some()
        {
            ambiguous.insert(target_index);
        }
    }
    targets.retain(|target, _| !ambiguous.contains(target));
    Ok(targets)
}

fn match_fragment_shots<'a>(
    openid: &str,
    fragment: &MatchRecord,
    shot_owners: &HashMap<&str, Option<&'a str>>,
) -> Option<(&'a str, (i64, i64))> {
    let mut owner = None;
    let mut shots = HashSet::new();
    let mut rounds = HashSet::new();
    let mut first = i64::MAX;
    let mut last = i64::MIN;
    for round in fragment.videos.iter().flat_map(|video| &video.rounds) {
        for event in round.round_clips.iter().flat_map(|clip| &clip.clip_events) {
            let Some((key, event_round, time)) = event
                .event_ext
                .as_ref()
                .and_then(|event| shot_key(event, openid))
            else {
                continue;
            };
            let Some(&candidate) = shot_owners.get(key.as_str()) else {
                continue;
            };
            let candidate = candidate?;
            if owner.is_some_and(|id| id != candidate)
                || round.round_id.parse().ok() != Some(event_round)
            {
                return None;
            }
            let time = parse_acl_local_time_ms(time)?;
            owner = Some(candidate);
            shots.insert(key);
            rounds.insert(event_round);
            first = first.min(time);
            last = last.max(time);
        }
    }
    if shots.len() < MIN_SHARED_SHOTS || rounds.len() < MIN_SHARED_ROUNDS {
        return None;
    }
    Some((owner?, (first, last)))
}

fn confirmed_end_time<'a>(
    openid: &str,
    target: &MatchRecord,
    fragment: &'a MatchRecord,
    settlement: &'a Settlement,
    (first, last): (i64, i64),
) -> Option<&'a str> {
    if (!target.open_id.is_empty() && target.open_id != openid)
        || fragment.matches_time <= target.matches_time
        || (!fragment.map.map_id.is_empty() && fragment.map.map_id != target.map.map_id)
        || (!fragment.agent.agent_id.is_empty() && fragment.agent.agent_id != target.agent.agent_id)
        || (!fragment.mode.is_empty() && fragment.mode != target.mode)
        || !settlement.agrees_with(&fragment.stats)
    {
        return None;
    }

    let start = parse_acl_local_time_ms(&target.game_start_time)?;
    let cutoff = parse_acl_local_time_ms(&target.game_end_time)?;
    let fragment_end = parse_acl_local_time_ms(&fragment.game_end_time)?;
    let settlement_end = parse_acl_local_time_ms(&settlement.end_time)?;
    if start > cutoff
        || first <= cutoff
        || last > fragment_end
        || last > settlement_end
        || fragment_end.abs_diff(settlement_end) > MAX_SETTLEMENT_DELAY_MS as u64
    {
        return None;
    }
    if settlement_end >= fragment_end {
        Some(&settlement.end_time)
    } else {
        Some(&fragment.game_end_time)
    }
}
