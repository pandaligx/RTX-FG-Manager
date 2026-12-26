// Rebuildable public index. Original recipes, users, votes and installation
// receipts are authoritative. No tokens, mail, links, comments or files here.
import {digest,need} from './contracts.mjs';
import {setupRenoIndex} from './renodx.mjs';
import {reviewIndex} from './review.mjs';
import {ranking,transaction} from './store.mjs';

function family(model) {
  const name=String(model).toUpperCase();
  const nvidia=/\bRTX\s*([2-5]0)\d{2}(?!\d)/.exec(name);
  if(nvidia)return 'RTX '+nvidia[1];
  if(/\bGTX\s*\d/.test(name))return 'GTX';
  if(/\bRADEON\b|\bRX\s*\d{3,4}/.test(name))return 'Radeon';
  if(/\bARC\b/.test(name))return 'Intel Arc';
  return 'other';
}

// A write marks affected IDs in the SAME transaction. This also covers an
// older service doing writes during rollback and direct administration over
// another connection. Repeated votes/installs coalesce before the next read.
function setup(db) {
  db.exec(
    'CREATE TABLE IF NOT EXISTS rank_state(slot INTEGER PRIMARY KEY,epoch INTEGER NOT NULL,remap INTEGER NOT NULL);'+
    'CREATE TABLE IF NOT EXISTS rank_queue(id TEXT PRIMARY KEY,edited INTEGER DEFAULT 0) WITHOUT ROWID;'+
    'CREATE TABLE IF NOT EXISTS rank_cards(id TEXT PRIMARY KEY,author TEXT,game TEXT,raw TEXT,'+
      'name TEXT,original TEXT,gameName TEXT,scheme TEXT,gpu TEXT,signature TEXT,title TEXT,'+
      'updated INTEGER,firstSeen INTEGER,classic INTEGER,likes INTEGER,downloads INTEGER,icon TEXT);'+
    'CREATE TABLE IF NOT EXISTS rank_counts(scope TEXT,kind TEXT,key TEXT,tag TEXT,n INTEGER,likes INTEGER,downloads INTEGER,peers INTEGER,classic INTEGER,PRIMARY KEY(scope,kind,key)) WITHOUT ROWID;'+
    'CREATE TABLE IF NOT EXISTS rank_header(game TEXT PRIMARY KEY,name TEXT,original TEXT,updated INTEGER,keys TEXT,icon TEXT) WITHOUT ROWID;'+
    'CREATE TABLE IF NOT EXISTS rank_names(raw TEXT,name TEXT,n INTEGER,classic INTEGER,PRIMARY KEY(raw,name)) WITHOUT ROWID;'+
    'CREATE INDEX IF NOT EXISTS votes_by_user ON likes(user,recipe);'+
    'CREATE INDEX IF NOT EXISTS reports_by_user ON reports(user,active,recipe);'
  );
  for(const [table,column] of Object.entries({
    recipes:'id',likes:'recipe',recipe_installs:'recipe',recipe_icons:'recipe',
    user_avatars:null,user_nicknames:null,game_keys:null,
  })) {
    for(const op of ['INSERT','UPDATE','DELETE']) {
      const ids=op==='INSERT'?['new']:op==='DELETE'?['old']:['new','old'];
      const enqueue=ref=>table==='recipes'
        ? 'INSERT INTO rank_queue VALUES('+ref+'.id,1) ON CONFLICT(id) DO UPDATE SET edited=1;'
        : 'INSERT INTO rank_queue(id) VALUES('+ref+'.'+column+') ON CONFLICT DO NOTHING;';
      const sql=column ? ids.map(enqueue).join('') :
        (table==='game_keys'?'UPDATE rank_state SET remap=1 WHERE slot=1 AND remap=0;':'UPDATE rank_state SET epoch=epoch+1 WHERE slot=1;');
      db.exec('CREATE TRIGGER IF NOT EXISTS rank_'+table+'_'+op+' AFTER '+op+' ON '+table+' BEGIN '+sql+' END;');
    }
  }
  db.exec(
    'CREATE TRIGGER IF NOT EXISTS rank_block AFTER UPDATE OF blocked ON users WHEN new.blocked<>old.blocked BEGIN '+
    'INSERT INTO rank_queue(id) SELECT id FROM recipes WHERE author=new.id ON CONFLICT DO NOTHING;'+
    'INSERT INTO rank_queue(id) SELECT recipe FROM likes WHERE user=new.id ON CONFLICT DO NOTHING; END;');
  return db.prepare('INSERT OR IGNORE INTO rank_state VALUES(1,1,0)').run().changes===1;
}

// Keep large index creation out of the request path. The initial snapshot
// and all auxiliary tables commit together; a failed migration is retryable.
function populate(db,visible,add) {
  const resolved=new Map();
  for(const row of db.prepare(visible).iterate())add(row,resolved);
  const summary=(scope,kind,key,peers='0')=>{
    const tag=kind==='author'?'rank_tag(author)':key;
    db.exec("INSERT INTO rank_counts SELECT "+scope+",'"+kind+"',"+key+","+tag+
      ",count(*),sum(likes),sum(downloads),"+peers+",sum(classic) FROM rank_cards GROUP BY 1,3");
  };
  summary('game','author','author');
  summary("''",'author','author','count(DISTINCT game)');
  summary("''",'game','game','count(DISTINCT author)');
  summary("''",'total',"'all'",'count(DISTINCT author)');
  summary('game','key','raw');
  for(const scope of ["''",'game']) {
    summary(scope,'scheme','scheme');
    summary(scope,'gpu','gpu');
  }
  db.exec('INSERT INTO rank_names SELECT raw,gameName,count(*),sum(classic) FROM rank_cards GROUP BY raw,gameName');
}

export function rankingIndex(db,directory) {
  const tagOf=id=>digest(id).slice(0,10);
  const visible=
    'SELECT r.id,r.author,r.game raw,r.content,r.updated,coalesce(r.created,r.updated) firstSeen,'+
    'coalesce(g.name,k.name) name,coalesce(g.original,k.original,\'\') original,i.hash icon,'+
    ranking.downloads+' downloads,'+ranking.likes+' likes FROM recipes r '+
    'JOIN users u ON r.author=u.id LEFT JOIN game_keys k ON k.id=r.game LEFT JOIN game_keys g ON g.id=k.canonical '+
    "LEFT JOIN recipe_icons i ON i.recipe=r.id WHERE r.status='visible' AND u.blocked=0";
  // The icon election can involve many authors. Only rerun it when the
  // membership or icon data actually change, never on a vote or download.
  let insert,review,header,unlist;
  function summarize(game) {
    if(!header.run(game,game,game).changes)unlist.run(game);
  }
  function add(row,resolved) {
    const id=row.id;
    const c=JSON.parse(row.content);
    const raw=row.raw;
    if(resolved.size>=8192)resolved.clear();
    if(!resolved.has(raw))resolved.set(raw,directory.resolve(raw));
    row.game=resolved.get(raw);
    row.classic=Number(!c.runtimes?.components?.some(v=>v.kind==='yanyun-nr'));
    row.gpu=family(c.gpuModel);
    row.gameName=c.game.name;
    row.scheme=c.scheme;
    insert.run(id,row.author,row.game,raw,row.name??row.gameName,row.original,row.gameName,row.scheme,
      row.gpu,c.authorName||'',c.title||'',row.updated,row.firstSeen,row.classic,row.likes,row.downloads,row.icon);
  }
  db.function('rank_tag',{deterministic:true,directOnly:true},tagOf);
  transaction(db,()=>{
    const first=setup(db);
    setupRenoIndex(db);
    insert=db.prepare('INSERT INTO rank_cards VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)');
    if(first)populate(db,visible,add);
    review=reviewIndex(db,first);
    db.exec(
    'CREATE INDEX IF NOT EXISTS rank_likes ON rank_cards(game,likes DESC,updated DESC,id);'+
    'CREATE INDEX IF NOT EXISTS rank_installs ON rank_cards(game,downloads DESC,updated DESC,id);'+
    'CREATE INDEX IF NOT EXISTS rank_time ON rank_cards(game,updated DESC,id);'+
    'CREATE INDEX IF NOT EXISTS rank_raw ON rank_cards(raw,updated DESC,id);'+
    'CREATE INDEX IF NOT EXISTS rank_author ON rank_cards(author,updated DESC,id);'+
    'CREATE INDEX IF NOT EXISTS rank_author_game ON rank_cards(author,game,updated DESC,id);'+
    'CREATE INDEX IF NOT EXISTS rank_icon ON rank_cards(game,icon,author,firstSeen) WHERE icon IS NOT NULL;'+
    'CREATE INDEX IF NOT EXISTS rank_best ON rank_counts(scope,kind,downloads DESC,likes DESC,n DESC,tag);'
    );
    header=db.prepare(`INSERT OR REPLACE INTO rank_header
      SELECT game,name,original,updated,
        (SELECT json_group_array(key) FROM (SELECT key FROM rank_counts WHERE scope=? AND kind='key' ORDER BY key LIMIT 24)),
        (SELECT icon FROM rank_cards WHERE game=? AND icon IS NOT NULL GROUP BY icon
          ORDER BY COUNT(DISTINCT author) DESC,MIN(firstSeen),icon LIMIT 1)
      FROM rank_cards WHERE game=? ORDER BY updated DESC,id LIMIT 1`);
    unlist=db.prepare('DELETE FROM rank_header WHERE game=?');
    if(first)for(const {key} of db.prepare("SELECT key FROM rank_counts WHERE scope='' AND kind='game'").iterate())summarize(key);
  });
  const current=db.prepare(visible+' AND r.id=?');
  const dirty=db.prepare('SELECT id FROM rank_queue LIMIT 1');
  const version=db.prepare('SELECT epoch,remap FROM rank_state WHERE slot=1');
  const pending=db.prepare('SELECT id,edited FROM rank_queue LIMIT 1024');
  const completed=db.prepare('DELETE FROM rank_queue WHERE id=?');
  const previous=db.prepare('SELECT * FROM rank_cards WHERE id=?');
  const erase=db.prepare('DELETE FROM rank_cards WHERE id=?');
  const count=db.prepare('INSERT INTO rank_counts VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(scope,kind,key) DO UPDATE SET '+
    'n=n+excluded.n,likes=likes+excluded.likes,downloads=downloads+excluded.downloads,'+
    'peers=peers+excluded.peers,classic=classic+excluded.classic RETURNING n');
  const remove=db.prepare('DELETE FROM rank_counts WHERE scope=? AND kind=? AND key=? AND n=0');
  const names=db.prepare('INSERT INTO rank_names VALUES(?,?,?,?) ON CONFLICT(raw,name) DO UPDATE SET '+
    'n=n+excluded.n,classic=classic+excluded.classic RETURNING n');
  const removeName=db.prepare('DELETE FROM rank_names WHERE raw=? AND name=? AND n=0');
  const revision=db.prepare('UPDATE rank_state SET epoch=epoch+1,remap=0 WHERE slot=1');
  // Membership changes, feedback and receipts touch the same nine totals.
  function counters({author,game,raw,scheme,gpu},add) {
    const inGame=add(game,'author',author);
    const newPlayer=add('','author',author,inGame);
    add('','game',game,inGame);
    add('','total','all',newPlayer);
    add(game,'key',raw);
    for(const scope of ['',game]) {
      add(scope,'scheme',scheme);
      add(scope,'gpu',gpu);
    }
  }
  function adjust(row,sign) {
    const {author,raw,gameName}=row;
    const likes=row.likes*sign,downloads=row.downloads*sign,legacy=row.classic*sign;
    const tag=tagOf(author);
    const add=(scope,kind,key,peers=0)=>{
      const {n}=count.get(scope,kind,key,kind==='author'?tag:key,sign,likes,downloads,peers,legacy);
      if(n===0)remove.run(scope,kind,key);
      return n===(sign===1?1:0)?sign:0;
    };
    // Count an author once per canonical game, even across platform aliases.
    counters(row,add);
    if(names.get(raw,gameName,sign,legacy).n===0)removeName.run(raw,gameName);
  }
  function batch() {
    const resolved=new Map(),touched=new Set();
    for(const {id,edited} of pending.all()) {
      if(edited)review(id);
      const old=previous.get(id);
      if(old) {adjust(old,-1);erase.run(id);}
      const row=current.get(id);
      if(row) {
        add(row,resolved);
        adjust(row,1);
      }
      if(old && (!row || row.game!==old.game))touched.add(old.game);
      if(row && (!old || edited || row.game!==old.game || row.icon!==old.icon ||
        row.author!==old.author || row.firstSeen!==old.firstSeen || row.original!==old.original ||
        (row.name??row.gameName)!==old.name))touched.add(row.game);
      completed.run(id);
    }
    for(const game of touched)summarize(game);
    revision.run();
  }
  function refresh() {
    const atomic=fn=>db.isTransaction ? fn() : transaction(db,fn);
    if(version.get().remap) atomic(()=>{
      // A mapping is a rare admin operation. Compare game keys rather than
      // touching unrelated cards; a route may also cease to be an alias.
      const enqueue=db.prepare('INSERT OR IGNORE INTO rank_queue(id) SELECT id FROM rank_cards WHERE raw=?');
      // Moderators use their own directory, including hidden recipes. Only
      // recompute fingerprints in groups whose explicit canonical ID moved.
      const reviewGroup=db.prepare('INSERT INTO rank_queue SELECT id,1 FROM review_cards WHERE game=? AND canonical<>? '+
        'ON CONFLICT(id) DO UPDATE SET edited=1');
      for(const {game,canonical} of db.prepare('SELECT DISTINCT r.game,coalesce(k.canonical,r.game) canonical '+
        'FROM (SELECT DISTINCT game FROM review_cards) r LEFT JOIN game_keys k ON k.id=r.game').all())
        reviewGroup.run(game,canonical);
      const meta=db.prepare('SELECT c.game,c.name,c.original,coalesce(g.name,k.name,c.gameName) expected,'+
        "coalesce(g.original,k.original,'') origin FROM rank_cards c LEFT JOIN game_keys k ON k.id=c.raw "+
        'LEFT JOIN game_keys g ON g.id=k.canonical WHERE c.raw=? LIMIT 1');
      for(const {raw} of db.prepare('SELECT DISTINCT raw FROM rank_names').all()) {
        const m=meta.get(raw);
        if(m && (m.game!==directory.resolve(raw)||m.name!==m.expected||m.original!==m.origin))enqueue.run(raw);
      }
      revision.run();
    });
    while(dirty.get())atomic(batch);
    return version.get().epoch;
  }
  const allowed=db.prepare("SELECT 1 FROM recipes r JOIN users u ON r.author=u.id WHERE r.id=? AND r.status='visible' AND u.blocked=0");
  const receipt=db.prepare('INSERT INTO recipe_installs(recipe,operation) VALUES(?,?) ON CONFLICT(recipe,operation) DO NOTHING');
  const bumpCard=db.prepare('UPDATE rank_cards SET likes=likes+?,downloads=downloads+? WHERE id=?');
  const bumpTotal=db.prepare('UPDATE rank_counts SET likes=likes+?,downloads=downloads+? WHERE scope=? AND kind=? AND key=?');
  function bump(id,likes,downloads) {
    const row=previous.get(id);
    if(!row)return refresh();
    need(row.likes+likes>=0,'service_busy',503);
    bumpCard.run(likes,downloads,id);
    counters(row,(scope,kind,key)=>{
      need(bumpTotal.run(likes,downloads,scope,kind,key).changes===1,'service_busy',503);
    });
    completed.run(id);
    revision.run();
  }
  function recordInstall(id,operation,onNew) {
    // BEGIN IMMEDIATE covers the visibility check, the idempotent receipt,
    // its quota and all aggregates. Reconcile older writers before applying
    // the one delta. No other writer can enqueue this card in between.
    return transaction(db,()=>{
      need(allowed.get(id),'install_target_gone',410);
      refresh();
      if(!receipt.run(id,operation).changes)return;
      onNew();
      bump(id,0,1);
    });
  }
  const active=db.prepare('SELECT 1 FROM users WHERE id=? AND blocked=0');
  const addLike=db.prepare('INSERT INTO likes VALUES(?,?,?) ON CONFLICT(recipe,revision,user) DO NOTHING');
  const removeLike=db.prepare('DELETE FROM likes WHERE recipe=? AND revision=? AND user=?');
  const addDislike=db.prepare('INSERT INTO dislikes VALUES(?,?,?) ON CONFLICT(recipe,revision,user) DO NOTHING');
  const removeDislike=db.prepare('DELETE FROM dislikes WHERE recipe=? AND revision=? AND user=?');
  function recordVote(id,revision,user,value,legacy) {
    // publish() holds the write lock across visibility and revision checks,
    // authoritative changes, counters and the personalized response.
    need(db.isTransaction,'service_busy',503);
    need(active.get(user),'session_expired',401);
    refresh();
    const delta=value===1 ? addLike.run(id,revision,user).changes : -removeLike.run(id,revision,user).changes;
    if(value===-1)addDislike.run(id,revision,user);
    else if(!legacy || value===1)removeDislike.run(id,revision,user);
    // Dislikes are read directly and do not change public ordering.
    if(delta)bump(id,delta,0);
  }
  refresh();
  return {refresh,recordInstall,recordVote};
}
