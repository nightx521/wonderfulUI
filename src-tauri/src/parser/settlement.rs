use crate::parser::model::MatchStats;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// A final result verified against the account and match identifiers in the
/// result event. Shot keys are for local reconciliation, never sent over IPC.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Settlement {
    pub end_time: String,
    pub kills: i64,
    pub deaths: i64,
    pub assists: i64,
    pub score: i64,
    pub rounds_won: i64,
    pub rounds_lost: i64,
    pub has_won: bool,
    pub shots: BTreeSet<String>,
}

pub(crate) fn merge_settlements(
    cached: &mut BTreeMap<String, Settlement>,
    fresh: BTreeMap<String, Settlement>,
) {
    for (id, mut settlement) in fresh {
        if let Some(previous) = cached.remove(&id) {
            settlement.retain_compatible_evidence(previous);
        }
        cached.insert(id, settlement);
    }
}

impl Settlement {
    pub fn retain_compatible_evidence(&mut self, previous: Self) {
        if self.end_time == previous.end_time
            && (self.kills, self.deaths, self.assists, self.score)
                == (
                    previous.kills,
                    previous.deaths,
                    previous.assists,
                    previous.score,
                )
            && (self.rounds_won, self.rounds_lost, self.has_won)
                == (previous.rounds_won, previous.rounds_lost, previous.has_won)
        {
            self.shots.extend(previous.shots);
        }
    }

    pub fn from_snapshot(
        record: &Value,
        snapshot: &Value,
        openid: &str,
        match_id: &str,
    ) -> Option<Self> {
        if snapshot["ss_type"].as_str()? != "match" {
            return None;
        }
        let result = &snapshot["ss_result_infos"];
        if result["GameID"].as_str()? != match_id || text_or_number(&result["OpenID"])? != openid {
            return None;
        }
        let end_time = result["EventTime"].as_str()?.trim();
        let stats = &record["stats"];
        let (kills, deaths, assists, score) = (
            nonnegative(&stats["kills"])?,
            nonnegative(&stats["deaths"])?,
            nonnegative(&stats["assists"])?,
            nonnegative(&stats["score"])?,
        );
        let (rounds_won, rounds_lost) = (
            nonnegative(&stats["rounds_won"])?,
            nonnegative(&stats["rounds_lost"])?,
        );
        let has_won = super::reader::snapshot_bool(&result["HasWon"])?;
        let is_draw = super::reader::snapshot_bool(&result["IsDraw"]);
        if end_time.is_empty()
            || (rounds_won == 0 && rounds_lost == 0)
            || has_won != (rounds_won > rounds_lost)
            || is_draw.is_some_and(|draw| draw != (rounds_won == rounds_lost))
            || (rounds_won == rounds_lost && is_draw != Some(true))
            || super::reader::snapshot_bool(&stats["has_won"]).is_some_and(|value| value != has_won)
            || result["Score"].as_str()? != format!("{rounds_won}:{rounds_lost}")
            || result["KDA"].as_str()? != format!("{kills}/{deaths}/{assists}")
            || nonnegative(&result["Points"])? != score
        {
            return None;
        }

        let shots = snapshot["ss_kill_infos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|event| shot_key(event, openid).map(|(key, _, _)| key))
            .collect();
        Some(Self {
            end_time: end_time.into(),
            kills,
            deaths,
            assists,
            score,
            rounds_won,
            rounds_lost,
            has_won,
            shots,
        })
    }

    pub fn agrees_with(&self, stats: &MatchStats) -> bool {
        stats.missing_stats.as_deref() == Some(&[])
            && stats.score_known == Some(true)
            && stats.result_known == Some(true)
            && (stats.kills, stats.deaths, stats.assists, stats.score)
                == (self.kills, self.deaths, self.assists, self.score)
            && (stats.rounds_won, stats.rounds_lost, stats.has_won)
                == (self.rounds_won, self.rounds_lost, self.has_won)
    }

    pub fn fill_missing(&self, stats: &mut MatchStats) {
        let placeholder = [
            stats.kills,
            stats.deaths,
            stats.assists,
            stats.score,
            stats.rounds_won,
            stats.rounds_lost,
        ] == [0; 6];
        let missing = stats.missing_stats.get_or_insert_with(Vec::new);
        for (key, dest, value) in [
            ("kills", &mut stats.kills, self.kills),
            ("deaths", &mut stats.deaths, self.deaths),
            ("assists", &mut stats.assists, self.assists),
            ("score", &mut stats.score, self.score),
        ] {
            if placeholder || missing.iter().any(|field| field == key) {
                *dest = value;
            }
        }
        missing.retain(|key| !matches!(key.as_str(), "kills" | "deaths" | "assists" | "score"));
        if placeholder || stats.score_known == Some(false) {
            stats.rounds_won = self.rounds_won;
            stats.rounds_lost = self.rounds_lost;
            stats.score_known = Some(true);
        }
        if placeholder || stats.result_known == Some(false) {
            stats.has_won = self.has_won;
            stats.result_known = Some(true);
        }
    }
}

/// Identical event identity in a clip and in a verified match snapshot. Keep
/// millisecond precision and include the local role and both combatant roles.
pub(crate) fn shot_key<'a>(event: &'a Value, openid: &str) -> Option<(String, u32, &'a str)> {
    if event["EventName"].as_str()? != "Shot" || text_or_number(&event["OpenID"])? != openid {
        return None;
    }
    let time = event["EventTime"].as_str()?.trim();
    let (_, millis) = time.rsplit_once('.')?;
    if millis.len() != 3 || !millis.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let round = u32::try_from(nonnegative(&event["RoundID"])?).ok()?;
    let role = text_or_number(&event["RoleID"])?;
    let agent = text_or_number(&event["AgentID"])?;
    let shooter = text_or_number(&event["ShootRoleID"])?;
    let victim = text_or_number(&event["KilledRoleID"])?;
    let encoded = serde_json::to_vec(&(time, openid, role, agent, round, shooter, victim)).ok()?;
    Some((format!("{:x}", Sha256::digest(encoded)), round, time))
}

fn nonnegative(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|value| *value >= 0)
}

fn text_or_number(value: &Value) -> Option<String> {
    match value {
        Value::String(value) if !value.trim().is_empty() => Some(value.trim().into()),
        Value::Number(value) if value.is_i64() || value.is_u64() => Some(value.to_string()),
        _ => None,
    }
}
