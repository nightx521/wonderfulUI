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
    if !is_competitive_match(target) {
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
    let mut before = tier.get("tier_before").and_then(rank_code);
    let after = tier.get("tier_after").and_then(rank_code);
    if before == Some(0) && after == Some(0) && resumed_before > 0 {
        // A verified continuation can replace a pair of unsettled rank placeholders.
        before = None;
    }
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

fn is_competitive_match(record: &MatchRecord) -> bool {
    let mode = record.mode.trim();
    if !mode.is_empty() {
        return mode.eq_ignore_ascii_case("competitive");
    }
    // Mirror the GUI's mode path normalization for the stats fallback.
    let recorded_mode: String = record
        .stats
        .mode_name
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .split('.')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '_' | ':' | '-'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let mode_key = ["primaryasset", "dataassetdesktop", "c"]
        .into_iter()
        .find_map(|suffix| recorded_mode.strip_suffix(suffix))
        .unwrap_or(&recorded_mode);
    matches!(mode_key, "competitive" | "竞技模式")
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
        || (!fragment.mode.trim().is_empty()
            && fragment.mode != target.mode
            && !(is_competitive_match(target) && is_competitive_match(fragment)))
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ranked_match(before: u32, after: u32) -> MatchRecord {
        let mut record = MatchRecord {
            mode: "competitive".into(),
            ..Default::default()
        };
        record.extras.insert(
            "tier".into(),
            json!({"tier_before": before, "tier_after": after}),
        );
        record
    }

    #[test]
    fn verified_resume_replaces_zero_placeholders_with_same_rank_or_promotion() {
        let target = ranked_match(0, 0);
        for after in [11, 12] {
            let fragment = ranked_match(11, after);
            assert_eq!(
                resumed_tier(&target, &fragment),
                Some(fragment.extras["tier"].clone())
            );
        }
    }

    #[test]
    fn verified_resume_preserves_the_unranked_start_of_a_placement() {
        let fragment = ranked_match(0, 12);
        assert_eq!(
            resumed_tier(&ranked_match(0, 0), &fragment),
            Some(fragment.extras["tier"].clone())
        );
    }

    #[test]
    fn verified_resume_preserves_conflicts_and_existing_transitions() {
        let fragment = ranked_match(11, 12);
        for (before, after) in [(10, 10), (11, 10), (0, 10), (10, 0)] {
            assert_eq!(resumed_tier(&ranked_match(before, after), &fragment), None);
        }
    }

    #[test]
    fn resume_rank_falls_back_to_stats_mode_only_for_a_blank_main_mode() {
        let mut target = ranked_match(0, 0);
        let fragment = ranked_match(11, 12);
        for (mode, recorded_mode) in [
            (" Competitive ", "unrated"),
            ("", " /Modes/ Competitive_PrimaryAsset.Competitive "),
            (" \t", r"\Modes\竞技模式_DataAssetDesktop.竞技模式"),
        ] {
            target.mode = mode.into();
            target.stats.mode_name = recorded_mode.into();
            assert_eq!(
                resumed_tier(&target, &fragment),
                Some(fragment.extras["tier"].clone())
            );
        }
        for mode in [" CustomGame ", "unrated"] {
            target.mode = mode.into();
            assert_eq!(resumed_tier(&target, &fragment), None);
        }
    }
}
