import {need} from './contracts.mjs';
import {kitVisibilitySql} from './runtimes.mjs';
import {ranking,selectRecipes} from './store.mjs';

// Short-lived, connection-local public indexes only. Never retain tokens,
// recipes, bylines, personalized responses, private lists or admin pages.
// Use the public revision when available. For legacy databases without
// the projection, check both local writes and PRAGMA data_version.
export function publicIndex(db,maxEntrySize=65536,refresh) {
  const local=db.prepare('SELECT total_changes() AS n');
  const remote=db.prepare('PRAGMA data_version');
  const entries=new Map();
  let version, external, bytes=0;
  return (key,now,load)=>{
    // With the public projection, a code request/session renewal is not a
    // leaderboard change. The DB-backed epoch covers other writers as well.
    const n=refresh ? refresh() : local.get().n, other=refresh ? 0 : remote.get().data_version;
    if(version!==n || external!==other){
      entries.clear();bytes=0;version=n;external=other;
    }
    const previous=entries.get(key);
    if(previous){
      if(now>=previous.at && now-previous.at<5)return previous.value;
      entries.delete(key);bytes-=previous.size;
    }
    const value=load();
    const size=2*(key.length+JSON.stringify(value).length);
    if(size<=maxEntrySize && size<=2*1024*1024){
      while(entries.size>=256 || bytes+size>2*1024*1024){
        const oldest=entries.keys().next().value;
        bytes-=entries.get(oldest).size;
        entries.delete(oldest);
      }
      entries.set(key,{value,size,at:now});
      bytes+=size;
    }
    return value;
  };
}

// General traffic is burst protection for a single service process. Keep
// account, verification, installation and SMTP budgets durable in SQLite.
export function trafficLimit(dbLimit,capacity=16384,maximum=180) {
  const counts=new Map();
  let minute;
  return (id,t)=>{
    const bucket=Math.floor(t/60);
    if(bucket!==minute){counts.clear();minute=bucket;}
    const used=counts.get(id) || 0;
    if(!used && counts.size>=capacity)return dbLimit(id,t);
    need(used<maximum,'rate_limited',429);
    counts.set(id,used+1);
  };
}

export function feedReader(db,index){
  // Page rank is shared, viewer state is not. Fetch up to 24 current rows
  // by primary key in one query, with the viewer bound on every request.
  const details=db.prepare(`WITH selected AS (
    SELECT q.key AS position,q.value AS id FROM json_each(?) q
  )
  SELECT detail.*,
    EXISTS(SELECT 1 FROM likes l WHERE l.recipe=detail.id AND l.revision=detail.revision AND l.user=?) viewerLike,
    EXISTS(SELECT 1 FROM dislikes d WHERE d.recipe=detail.id AND d.revision=detail.revision AND d.user=?) viewerDislike,
    EXISTS(SELECT 1 FROM reports p WHERE p.recipe=detail.id AND p.user=? AND p.active=1) viewerReport
  FROM selected CROSS JOIN (${selectRecipes} WHERE r.status!='deleted' AND author.blocked=0) detail
  ON detail.id=selected.id WHERE (detail.status='visible' OR ?=1)
  ORDER BY selected.position`);
  const summary=db.prepare('SELECT n,classic FROM rank_counts WHERE scope=? AND kind=? AND key=?');
  const renoRaw=db.prepare("SELECT COUNT(*) n FROM rank_cards WHERE raw=? AND scheme='mfg-unlock-renodx'");
  const pages=new Map();
  return ({game,canonical,group,sort,offset,mine,reported,user,supportsKit,supportsReno,crossStore,t})=>{
    need(Object.hasOwn(ranking,sort),'invalid_sort');
    const load=()=>{
      if(!mine && !reported) {
        const counts=crossStore ? summary.get('','game',canonical) : summary.get(canonical,'key',game);
        // Keep offsets and totals consistent for clients predating the new
        // profile. The per-game count is already maintained by the rank index.
        const reno=supportsReno ? 0 : summary.get(canonical,'scheme','mfg-unlock-renodx')?.n ?? 0;
        const hidden=reno && !crossStore ? renoRaw.get(game).n : reno;
        const total=((supportsKit?counts?.n:counts?.classic) ?? 0)-hidden;
        if(!total || offset>=total) return {ids:[],total};
        const key=[sort,crossStore,supportsKit,supportsReno].join('/');
        if(!pages.has(key)) {
          const order=sort==='updated'?'':sort+' DESC,';
          const where=(crossStore?'game':'raw')+'=?'+(supportsKit?'':' AND classic=1')+(supportsReno?'':" AND scheme<>'mfg-unlock-renodx'");
          pages.set(key,db.prepare('SELECT id FROM rank_cards WHERE '+where+' ORDER BY '+order+'updated DESC,id LIMIT 25 OFFSET ?'));
        }
        return {ids:pages.get(key).all(crossStore?canonical:game,offset).map(r=>r.id),total};
      }
      const visibility=mine ? "r.author=?" :
        'r.id IN (SELECT recipe FROM reports WHERE user=? AND active=1)';
      const scope=` FROM recipes r JOIN users author ON author.id=r.author
        WHERE r.game IN (${group.map(()=>'?')}) AND author.blocked=0 AND r.status!='deleted'
        AND ${visibility}${kitVisibilitySql(supportsKit)}${supportsReno?'':" AND json_extract(r.content,'$.scheme')<>'mfg-unlock-renodx'"}`;
      const args=[...group,user.id];
      const order=sort==='updated'?'':ranking[sort]+' DESC,';
      const ids=db.prepare('SELECT r.id'+scope+' ORDER BY '+order+'r.updated DESC,r.id LIMIT 25 OFFSET ?')
        .all(...args,offset).map(r=>r.id);
      const total=ids.length<25 && (offset===0 || ids.length) ? offset+ids.length
        : Number(db.prepare('SELECT COUNT(*) n'+scope).get(...args).n);
      return {ids,total};
    };
    const {ids,total}=mine || reported ? load() :
      index(JSON.stringify(['feed',game,sort,offset,crossStore,supportsKit,supportsReno]),t,load);
    const viewer=user?.id ?? null;
    const rows=ids.length?details.all(JSON.stringify(ids.slice(0,24)),viewer,viewer,viewer,Number(mine||reported)):[];
    return {rows,total,nextOffset:ids.length>24?offset+24:null};
  };
}
