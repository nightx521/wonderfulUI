import type { MatchRecord } from '@wonderful-ui/parser';
import { agentCn, mapCn, modeCn } from './filters.ts';
import { lookupGameModeAsset } from './valorant-assets.ts';
import { matchMarkKey } from './storage.ts';

export interface SearchContext {
  accounts: Map<string, { nick?: string; tag?: string; customName?: string; formerNames?: string[] }>;
  marks: Map<string, { note?: string }>;
  matchMarks?: Map<string, { favorite?: boolean; note?: string }>;
}
export interface SearchHit {
  reason: string;
  // Null means the match itself satisfied every term.
  paths: Set<string> | null;
}
type Field = [string, string | undefined];

export const keywords = (query: string) => query.trim().toLowerCase().split(/\s+/).filter(Boolean);

function fieldHit(fields: Field[], term: string, videoScope = false): string {
  for (const [label, text] of fields) {
    if (typeof text !== 'string' || !text) continue;
    const value = text.toLowerCase();
    if (!videoScope && term.startsWith('#')) {
      if (label === '标签') {
        if (value !== term) continue;
      } else if (label === '对局备注') {
        if (!value.includes(term)) continue;
      } else {
        continue;
      }
    } else if (label === '对局编号') {
      if (!value.startsWith(term)) continue;
    } else if (!value.includes(term)) continue;
    if (label === '对局编号') return '对局编号前缀 ' + term;
    const index = value.indexOf(term);
    const start = Math.max(0, index - 8);
    return label + ' · ' + (start ? '…' : '') + text.slice(start, index + term.length + 20).replace(/\s+/g, ' ');
  }
  return '';
}

function matchFields(m: MatchRecord, ctx?: SearchContext): Field[] {
  const a = ctx?.accounts.get(m.openID);
  const tag = a?.tag ? '#' + String(a.tag).replace(/^#/, '') : '';
  const original = (m as MatchRecord & { source_match_id?: string }).source_match_id;
  const id = m.matches_id.startsWith('history:') ? original : m.matches_id;
  const matchNote = ctx?.matchMarks?.get(matchMarkKey(m))?.note;
  const fields: Field[] = [
    ['标签', tag],
    ['账户', a?.customName],
    ['账户', a?.nick && a.nick + tag],
  ];
  // 纳入账户曾用名及其历史 #标签，方便按改名前昵称或旧编号找回历史对局
  for (const former of a?.formerNames ?? []) {
    if (!former) continue;
    const hashAt = former.lastIndexOf('#');
    if (hashAt >= 0 && hashAt + 1 < former.length) {
      fields.push(['标签', '#' + former.slice(hashAt + 1)]);
    }
    fields.push(['曾用名', former]);
  }
  fields.push(
    ['对局备注', matchNote],
    ['英雄', agentCn(m)],
    ['英雄', m.agent?.agent_name],
    ['地图', mapCn(m)],
    ['模式', modeCn(m)],
    ['模式', lookupGameModeAsset(m)?.en],
    ['对局编号', id],
  );
  return fields;
}

export function searchMatch(m: MatchRecord, terms: string[], ctx?: SearchContext, only?: {
  path: string; note?: string; kind: string; name: string;
}): SearchHit | null {
  if (!terms.length) return { reason: '', paths: null };
  const fields = matchFields(m, ctx);
  const hits = terms.map(t => fieldHit(fields, t));
  const rest = terms.filter((_, i) => !hits[i]);
  if (!rest.length) return { reason: hits.join(' · '), paths: null };
  // Keep video-specific words on one clip. Never combine a note on one video
  // with the type of another when narrowing a batch.
  const videos = only ? [only] : m.videos.map(v => ({
    path: v.video_src, name: v.video_name, kind: v.video_type, note: ctx?.marks.get(v.video_src)?.note,
  }));
  const paths = new Set<string>();
  let matched = false;
  let reason = '';
  for (const v of videos) {
    const values: Field[] = [['备注', v.note], ['视频类型', v.kind], ['视频名称', v.name]];
    const found = rest.map(t => fieldHit(values, t, true));
    if (!found.every(Boolean)) continue;
    matched = true;
    if (v.path) paths.add(v.path);
    reason ||= found.join(' · ');
  }
  return matched ? { reason, paths } : null;
}

export function searchDetached(terms: string[], fields: string[]) {
  return terms.every(t => fields.some(value => value.toLowerCase().includes(t)));
}
