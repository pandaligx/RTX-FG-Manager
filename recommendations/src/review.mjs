import {createHash} from 'node:crypto';
import {need,text} from './contracts.mjs';
import {publicRecipe} from './store.mjs';

// Private moderation index, including hidden or blocked authors. No notes,
// contact details or links. A match is only a suggestion for the moderator.
// Preserve the previous duplicate criteria, including the sorted loader names.
function fingerprint(game,c) {
  return createHash('sha256').update(JSON.stringify([game,c.platform,c.edition,c.scheme,c.patchVersion,
    [...(c.entries || [])].sort(),c.renderer,c.gpuAlias,c.neuralRuntime,
    c.gpuModel?.toLowerCase().replaceAll(' ',''),c.driver,c.presets?.values,c.runtimes])).digest();
}

export function reviewIndex(db,first) {
  db.exec(`CREATE TABLE IF NOT EXISTS review_cards(
      id TEXT PRIMARY KEY,game TEXT,canonical TEXT,updated INTEGER,status TEXT,name TEXT,title TEXT,group_id BLOB,duplicate INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE IF NOT EXISTS review_groups(group_id BLOB PRIMARY KEY,n INTEGER) WITHOUT ROWID;`);
  const scan="SELECT r.id,r.game,coalesce(k.canonical,r.game) canonical,r.updated,r.status,r.content "+
    "FROM recipes r LEFT JOIN game_keys k ON k.id=r.game WHERE r.status<>'deleted'";
  const insert=db.prepare('INSERT INTO review_cards VALUES(?,?,?,?,?,?,?,?,0)');
  function put(row) {
    const c=JSON.parse(row.content);
    const key=fingerprint(row.canonical,c);
    insert.run(row.id,row.game,row.canonical,row.updated,row.status,c.game.name,c.title,key);
    return key;
  }
  if(first) {
    for(const row of db.prepare(scan).iterate())put(row);
    db.exec(`INSERT INTO review_groups SELECT group_id,count(*) FROM review_cards GROUP BY group_id;
      UPDATE review_cards SET duplicate=1 WHERE group_id IN (SELECT group_id FROM review_groups WHERE n>1);`);
  }
  db.exec(`CREATE INDEX IF NOT EXISTS review_recent ON review_cards(updated DESC,id);
    CREATE INDEX IF NOT EXISTS review_status ON review_cards(status,updated DESC,id);
    CREATE INDEX IF NOT EXISTS review_game ON review_cards(game,canonical);
    CREATE INDEX IF NOT EXISTS review_duplicates ON review_cards(group_id);
    CREATE INDEX IF NOT EXISTS review_pending ON review_cards(updated DESC,id) WHERE duplicate=1;
    CREATE INDEX IF NOT EXISTS review_active ON reports(recipe,user) WHERE active=1;`);
  const read=db.prepare(scan+' AND r.id=?');
  const erase=db.prepare('DELETE FROM review_cards WHERE id=? RETURNING group_id');
  const lower=db.prepare('UPDATE review_groups SET n=n-1 WHERE group_id=? RETURNING n');
  const discard=db.prepare('DELETE FROM review_groups WHERE group_id=? AND n=0');
  const raise=db.prepare('INSERT INTO review_groups VALUES(?,1) ON CONFLICT(group_id) DO UPDATE SET n=n+1 RETURNING n');
  const setGroup=db.prepare('UPDATE review_cards SET duplicate=? WHERE group_id=?');
  const mark=db.prepare('UPDATE review_cards SET duplicate=1 WHERE id=?');
  return id=>{
    const before=erase.get(id);
    if(before) {
      const count=lower.get(before.group_id).n;
      if(!count)discard.run(before.group_id);
      else if(count===1)setGroup.run(0,before.group_id);
    }
    const row=read.get(id);
    if(row) {
      const key=put(row),{n}=raise.get(key);
      if(n===2)setGroup.run(1,key);
      else if(n>2)mark.run(id);
    }
  };
}

// Resolve only the current page to full recipes. Hidden content never enters
// the public index, and neither admin responses nor user state are cached.
export function reviewReader(db,lookup) {
  const reasons=db.prepare('SELECT p.reason FROM reports p JOIN users u ON u.id=p.user '+
    'WHERE p.recipe=? AND p.active=1 AND u.blocked=0 ORDER BY p.created DESC');
  const blocked=db.prepare('SELECT blocked FROM users WHERE id=?');
  const duplicates=db.prepare('SELECT n FROM review_cards c JOIN review_groups g ON g.group_id=c.group_id WHERE c.id=?');
  return (url,user)=>{
    const offset=Number(url.searchParams.get('offset')||0), filter=url.searchParams.get('filter')||'all';
    const query=text(url.searchParams.get('q')||'',120,true);
    const maxOffset=1_000_000;
    need(Number.isSafeInteger(offset) && offset>=0 && offset<=maxOffset,'invalid_page');
    need(['all','visible','hidden','reported','duplicates'].includes(filter),'invalid_filter');
    const clauses=[],args=[];
    if(filter==='visible' || filter==='hidden') {clauses.push('status=?');args.push(filter);}
    if(filter==='reported')clauses.push('id IN (SELECT p.recipe FROM reports p JOIN users u ON u.id=p.user WHERE p.active=1 AND u.blocked=0)');
    if(filter==='duplicates')clauses.push('duplicate=1');
    if(query) {
      clauses.push("(name LIKE ? ESCAPE '\\' OR title LIKE ? ESCAPE '\\' OR game=?)");
      const pattern='%'+query.replace(/[\\%_]/g,c=>'\\'+c)+'%';
      args.push(pattern,pattern,query);
    }
    const where=clauses.length?' WHERE '+clauses.join(' AND '):'';
    const scope=' FROM review_cards'+where;
    const rows=db.prepare('SELECT id'+scope+' ORDER BY updated DESC,id LIMIT 25 OFFSET ?').all(...args,offset);
    const total=rows.length<25 && (!offset || rows.length) ? offset+rows.length : db.prepare('SELECT COUNT(*) n'+scope).get(...args).n;
    const items=rows.slice(0,24).map(({id})=>{
      const row=lookup(id);
      const reports=reasons.all(id).map(r=>r.reason);
      return {...publicRecipe(db,row,user,true),reports:reports.length,duplicateCount:duplicates.get(id).n,
        authorBlocked:!!blocked.get(row.author).blocked,reasons:reports};
    });
    return {items,total,nextOffset:rows.length>24 && offset+24<=maxOffset?offset+24:null};
  };
}
