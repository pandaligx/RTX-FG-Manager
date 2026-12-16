import { DatabaseSync } from 'node:sqlite';
import { need } from './contracts.mjs';

export function openStore(path) {
  const db = new DatabaseSync(path);
  const version=db.prepare('PRAGMA user_version').get().user_version;
  need(version <= 5, 'database_newer_than_service', 503);
  db.exec(`PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;
    CREATE TABLE IF NOT EXISTS users(id TEXT PRIMARY KEY,email TEXT UNIQUE NOT NULL,blocked INTEGER NOT NULL DEFAULT 0,created INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS user_nicknames(user TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
      nickname TEXT NOT NULL CHECK(length(nickname) BETWEEN 1 AND 32)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS user_links(user TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
      revision INTEGER NOT NULL CHECK(revision>0),links TEXT NOT NULL CHECK(json_valid(links))) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS user_avatars(user TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
      avatar INTEGER NOT NULL CHECK(avatar BETWEEN 1 AND 255)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS sessions(hash TEXT PRIMARY KEY,user TEXT NOT NULL REFERENCES users(id),expires INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS codes(id TEXT PRIMARY KEY,email TEXT NOT NULL,hash TEXT NOT NULL,expires INTEGER NOT NULL,attempts INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE IF NOT EXISTS limits(key TEXT NOT NULL,bucket INTEGER NOT NULL,count INTEGER NOT NULL,PRIMARY KEY(key,bucket));
    CREATE TABLE IF NOT EXISTS recipes(id TEXT PRIMARY KEY,author TEXT NOT NULL REFERENCES users(id),game TEXT NOT NULL,
      revision INTEGER NOT NULL DEFAULT 1,status TEXT NOT NULL DEFAULT 'visible',content TEXT NOT NULL,updated INTEGER NOT NULL,
      submission TEXT NOT NULL,UNIQUE(author,submission));
    CREATE INDEX IF NOT EXISTS recipes_game ON recipes(game,status,updated);
    CREATE TABLE IF NOT EXISTS recipe_installs(recipe TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
      operation TEXT NOT NULL, PRIMARY KEY(recipe,operation)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS likes(recipe TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
      revision INTEGER NOT NULL,user TEXT NOT NULL REFERENCES users(id),PRIMARY KEY(recipe,revision,user));
    CREATE TABLE IF NOT EXISTS dislikes(recipe TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
      revision INTEGER NOT NULL,user TEXT NOT NULL REFERENCES users(id),PRIMARY KEY(recipe,revision,user));
    CREATE TABLE IF NOT EXISTS reports(recipe TEXT NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
      user TEXT NOT NULL REFERENCES users(id),reason TEXT NOT NULL,created INTEGER NOT NULL,PRIMARY KEY(recipe,user));
    CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY,actor TEXT NOT NULL,action TEXT NOT NULL,target TEXT NOT NULL,created INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS service_state(key TEXT PRIMARY KEY,value TEXT NOT NULL);`);
  if(version<3) transaction(db,()=>{
    db.exec(`ALTER TABLE reports ADD COLUMN active INTEGER NOT NULL DEFAULT 1;
      ALTER TABLE reports ADD COLUMN reviewed_revision INTEGER NOT NULL DEFAULT 0;
      PRAGMA user_version=3;`);
  });
  if(version<4) transaction(db,()=>{
    db.exec(`CREATE TABLE game_keys(id TEXT PRIMARY KEY,canonical TEXT NOT NULL,name TEXT NOT NULL,original TEXT NOT NULL);
      CREATE INDEX game_keys_canonical ON game_keys(canonical);
      CREATE TABLE game_mapping_changes(id INTEGER PRIMARY KEY,source TEXT NOT NULL,target TEXT NOT NULL,changes TEXT NOT NULL,created INTEGER NOT NULL,actor TEXT NOT NULL,undone INTEGER NOT NULL DEFAULT 0);
      PRAGMA user_version=4;`);
  });
  if(version<5) transaction(db,()=>{
    // Older revisions did not retain the original publication date. Do not invent it.
    db.exec(`ALTER TABLE recipes ADD COLUMN created INTEGER;
      UPDATE recipes SET created=updated WHERE revision=1;
      PRAGMA user_version=5;`);
  });
  // These are additive on existing v5 databases. Keep a short busy wait in
  // the request path: DatabaseSync runs on the HTTP event loop.
  db.exec(`CREATE INDEX IF NOT EXISTS sessions_by_user ON sessions(user,expires DESC);
    CREATE INDEX IF NOT EXISTS sessions_expiry ON sessions(expires);
    CREATE INDEX IF NOT EXISTS codes_expiry ON codes(expires);
    CREATE INDEX IF NOT EXISTS codes_email_expiry ON codes(email,expires DESC);
    CREATE INDEX IF NOT EXISTS limits_expiry ON limits(bucket);
    CREATE INDEX IF NOT EXISTS recipes_by_author_game ON recipes(author,game,status);
    CREATE INDEX IF NOT EXISTS recipes_author_recent ON recipes(author,updated DESC,id) WHERE status='visible';
    CREATE TABLE IF NOT EXISTS recipe_icons(
      recipe TEXT PRIMARY KEY REFERENCES recipes(id) ON DELETE CASCADE,
      hash TEXT NOT NULL CHECK(length(hash)=64),
      pixels BLOB NOT NULL CHECK(length(pixels)=16384));
    CREATE INDEX IF NOT EXISTS recipe_icons_public ON recipe_icons(hash,recipe);
    PRAGMA busy_timeout=75;`);
  return db;
}
export function isStoreBusy(error) {
  return error?.code==='ERR_SQLITE_ERROR' && [5,6].includes(error.errcode & 255);
}
export function transaction(db, operation) {
  db.exec('BEGIN IMMEDIATE');
  try { const value = operation(); db.exec('COMMIT'); return value; }
  catch (error) { db.exec('ROLLBACK'); throw error; }
}
export function limit(db, key, now, seconds, max) {
  const bucket = Math.floor(now / seconds) * seconds;
  // One atomic update, also usable inside the transaction issuing a code.
  const result=db.prepare(`INSERT INTO limits VALUES(?,?,1)
    ON CONFLICT(key,bucket) DO UPDATE SET count=count+1 WHERE count<?`).run(key,bucket,max);
  need(result.changes===1,'rate_limited',429);
}
export function cleanExpired(db, now) {
  // Expiry is enforced on every read. A large expired backlog must not
  // turn the first request of the hour into an unbounded write transaction.
  return transaction(db,()=>{
    let more=false;
    for (const [table,column,before] of [['sessions','expires',now],['codes','expires',now],['limits','bucket',now-2*86400]]) {
      const {changes}=db.prepare('DELETE FROM '+table+' WHERE rowid IN (SELECT rowid FROM '+
        table+' WHERE '+column+'<? ORDER BY '+column+' LIMIT 256)').run(before);
      if(changes===256)more=true;
    }
    return more;
  });
}
export const ranking = {
  likes:`(SELECT COUNT(*) FROM likes l JOIN users u ON l.user=u.id
    WHERE l.recipe=r.id AND l.revision=r.revision AND u.blocked=0)`,
  downloads:'(SELECT COUNT(*) FROM recipe_installs i WHERE i.recipe=r.id)',
  updated:'r.updated',
};
// Use current public counters for hot cards. Hidden cards, unprocessed edits
// and receipts from an older writer still use the authoritative tables.
export const selectRecipes = `SELECT r.*,n.nickname,COALESCE(a.avatar,0) avatar,h.links linkedProfiles,
  COALESCE(stats.downloads,${ranking.downloads}) downloads,COALESCE(stats.likes,${ranking.likes}) likes,
  (SELECT COUNT(*) FROM dislikes l JOIN users u ON l.user=u.id
  WHERE l.recipe=r.id AND l.revision=r.revision AND u.blocked=0) dislikes
  FROM recipes r JOIN users author ON author.id=r.author LEFT JOIN user_avatars a ON a.user=r.author
  LEFT JOIN user_nicknames n ON n.user=r.author
  LEFT JOIN user_links h ON h.user=r.author
  LEFT JOIN rank_cards stats ON stats.id=r.id AND NOT EXISTS(SELECT 1 FROM rank_queue dirty WHERE dirty.id=r.id)`;
export function publicRecipe(db,row,user,feedback=false,reporting=false,dates=false) {
  const content=JSON.parse(row.content);
  // No profile row means legacy per-post links. Even an explicitly empty
  // profile takes precedence, so disconnecting never resurrects old links.
  if (row.linkedProfiles != null) {
    const links=JSON.parse(row.linkedProfiles);
    if (content.links?.tutorial) links.tutorial=content.links.tutorial;
    if (Object.keys(links).length) content.links=links;
    else delete content.links;
  }
  return { id:row.id,author:row.author,revision:row.revision,updatedAt:row.updated,likes:Number(row.likes || 0),
    ...(dates ? {createdAt:row.created ?? null} : {}),
    liked:!!(user && (row.viewerLike ?? db.prepare('SELECT 1 FROM likes WHERE recipe=? AND revision=? AND user=?').get(row.id,row.revision,user.id))),
    ...(feedback ? {dislikes:Number(row.dislikes || 0),disliked:!!(user && (row.viewerDislike ?? db.prepare('SELECT 1 FROM dislikes WHERE recipe=? AND revision=? AND user=?').get(row.id,row.revision,user.id)))} : {}),
    ...(reporting ? {reported:!!(user && (row.viewerReport ?? db.prepare('SELECT 1 FROM reports WHERE recipe=? AND user=? AND active=1').get(row.id,user.id)))} : {}),
    mine:user?.id===row.author,status:row.status,content };
}
export function deleteRecipe(db,id,now) {
  db.prepare("UPDATE recipes SET status='deleted',content='{}',revision=revision+1,updated=? WHERE id=?").run(now,id);
  for(const table of ['likes','dislikes','reports','recipe_installs','recipe_icons']) db.prepare(`DELETE FROM ${table} WHERE recipe=?`).run(id);
}
