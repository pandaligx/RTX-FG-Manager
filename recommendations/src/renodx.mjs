// Tier 0 predates RenoDX, 1 accepts only the original 64-bit profile,
// 2 also knows SceneFeed 2.1 and the independent 32-bit installation.
const standalone='mfg-unlock-renodx';
const helper='mfg-unlock-renodx-x86';

export function requiredRenoTier(content) {
  if(content.scheme===standalone) return content.patchVersion==='2.0.0' ? 1 : 2;
  return content.scheme===helper ? 2 : 0;
}

function tierSql(scheme,content) {
  return `CASE ${scheme}
    WHEN '${standalone}' THEN CASE WHEN json_extract(${content},'$.patchVersion')='2.0.0' THEN 1 ELSE 2 END
    WHEN '${helper}' THEN 2 ELSE 0 END`;
}

// Only project relevant visible IDs. A previous service can still use the
// original rank_cards schema, including during a rollback. The initial
// backfill and ongoing insert/delete hooks share the rank transaction.
export function setupRenoIndex(db) {
  const first=!db.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='rank_reno'").get();
  db.exec(`CREATE TABLE IF NOT EXISTS rank_reno(id TEXT PRIMARY KEY,game TEXT,raw TEXT,tier INTEGER) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS rank_reno_game ON rank_reno(game,tier);
    CREATE INDEX IF NOT EXISTS rank_reno_raw ON rank_reno(raw,tier);
    CREATE TRIGGER IF NOT EXISTS rank_reno_insert AFTER INSERT ON rank_cards
    WHEN new.scheme IN ('${standalone}','${helper}') BEGIN
      INSERT INTO rank_reno SELECT new.id,new.game,new.raw,${tierSql('new.scheme','content')}
      FROM recipes WHERE id=new.id;
    END;
    CREATE TRIGGER IF NOT EXISTS rank_reno_delete AFTER DELETE ON rank_cards
    WHEN old.scheme IN ('${standalone}','${helper}') BEGIN
      DELETE FROM rank_reno WHERE id=old.id;
    END;`);
  if(first) db.exec(`INSERT INTO rank_reno SELECT c.id,c.game,c.raw,${tierSql('c.scheme','r.content')}
    FROM rank_cards c JOIN recipes r ON c.id=r.id WHERE c.scheme IN ('${standalone}','${helper}')`);
}

export function hiddenRenoCount(db) {
  const byGame=db.prepare('SELECT COUNT(*) n FROM rank_reno WHERE game=? AND tier>?');
  const byRaw=db.prepare('SELECT COUNT(*) n FROM rank_reno WHERE raw=? AND tier>?');
  return (game,tier,crossStore=true)=>tier>=2 ? 0 : (crossStore?byGame:byRaw).get(game,tier).n;
}

export function renoVisibilitySql(tier,personal=false) {
  if(tier>=2) return '';
  if(personal) return ` AND ${tierSql("json_extract(r.content,'$.scheme')",'r.content')}<=${tier===1?1:0}`;
  if(tier===0) return ` AND scheme NOT IN ('${standalone}','${helper}')`;
  return ` AND (scheme NOT IN ('${standalone}','${helper}') OR NOT EXISTS
    (SELECT 1 FROM rank_reno rr WHERE rr.id=rank_cards.id AND tier>1))`;
}
