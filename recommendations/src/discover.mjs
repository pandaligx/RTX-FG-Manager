import {gameId, need, text} from './contracts.mjs';
import {publicTitle,titleFilter} from './cloud-titles.mjs';

const pageSize = 100;
const line = value=>value.replace(/[\s\p{Cc}]+/gu,' ').trim();

// Global and per-game rankings share the same rollups. Select only ten
// contributors and ten picks. Neither user IDs, raw hardware strings nor
// personal fields enter the cached public snapshot.
export function discoverReader(db, directory, index) {
  const totals=db.prepare('SELECT n recipes,downloads,likes,peers players FROM rank_counts WHERE scope=\'\' AND kind=? AND key=?');
  const currentGames=`SELECT s.key id,s.n recipes,s.downloads,s.likes,s.peers players,
    c.updated updatedAt,c.name,c.original,c.keys,c.icon
    FROM rank_counts s CROSS JOIN rank_header c ON c.game=s.key
    WHERE s.scope='' AND s.kind='game'`;
  const order=' ORDER BY s.downloads DESC,s.likes DESC,s.n DESC,s.tag';
  const gameCount=db.prepare('SELECT count(*) n FROM rank_header');
  const page=db.prepare(currentGames+order+' LIMIT 100 OFFSET ?');
  const one=db.prepare(currentGames+' AND s.key=?');
  const search=db.prepare(`SELECT s.key id,c.name,c.original
    FROM rank_counts s CROSS JOIN rank_header c ON c.game=s.key
    WHERE s.scope='' AND s.kind='game'`+order);
  function label({id,name,original}) {
    name=line(name);
    original=line(original);
    return {id,name,original,...publicTitle(id,name,original)};
  }
  function item({keys,icon,...row},rank) {
    return {...row,...label(row),rank,keys:JSON.parse(keys),icon:icon||undefined};
  }
  function games(query,offset,total) {
    let matches=total;
    let items=[];
    if(query) {
      // Preserve global ranks through filtering. Do not build or cache a
      // response containing the complete directory for each search term.
      const accept=titleFilter(query);
      let rank=0;
      matches=0;
      for(const row of search.iterate()) {
        rank++;
        if(!accept(label(row)))continue;
        if(matches++>=offset && items.length<pageSize)items.push(item(one.get(row.id),rank));
      }
    } else if(offset<total)items=page.all(offset).map((row,i)=>item(row,offset+i+1));
    const end=offset+pageSize;
    return {matches,items,nextOffset:end<matches?end:null};
  }
  const leaders=db.prepare(`SELECT tag id, n recipes,likes,downloads,peers games,key FROM rank_counts
    WHERE scope=? AND kind='author' ORDER BY downloads DESC,likes DESC,n DESC,tag LIMIT 10`);
  const byline=local=>db.prepare(`SELECT coalesce(n.nickname,c.signature) name,coalesce(a.avatar,0) avatar
    FROM rank_cards c LEFT JOIN user_nicknames n ON c.author=n.user LEFT JOIN user_avatars a ON c.author=a.user
    WHERE c.author=? ${local?'AND c.game=?':''} ORDER BY c.updated DESC,c.id LIMIT 1`);
  const globalAuthor=byline(false),gameAuthor=byline(true);
  const shares=db.prepare(`SELECT id,title,scheme,downloads,likes,updated updatedAt FROM rank_cards
    WHERE game=? ORDER BY downloads DESC,updated DESC,id LIMIT 10`);
  const segments=db.prepare(`SELECT key id,n recipes,likes,downloads FROM rank_counts
    WHERE scope=? AND kind=? ORDER BY n DESC,downloads DESC,likes DESC,key`);
  const categories=(scope,kind)=>segments.all(scope,kind).map(row=>({...row}));
  function read(game) {
    const scope=game || '';
    const data=game ? one.all(game) : [];
    const sums=totals.get(game?'game':'total',game||'all') || {recipes:0,downloads:0,likes:0,players:0};
    return {
      schema:1,game,totals:{...sums,games:game?data.length:gameCount.get().n},
      items:data.map(row=>item(row,1)),
      players:leaders.all(scope).map(({key,...row})=>{
        const {name,avatar}=game ? gameAuthor.get(key,game) : globalAuthor.get(key);
        return {...row,name:line(name),games:game?1:row.games,avatar:avatar>=1&&avatar<=148 ? avatar : parseInt(row.id.slice(0,2),16)%48+1};
      }),
      schemes:categories(scope,'scheme'),
      graphics:categories(scope,'gpu'),
      picks:game ? shares.all(game).map(row=>({...row,title:line(row.title)})) : [],
    };
  }
  return (url,t) => {
    const p=url.searchParams;
    const requested=p.has('game') ? gameId(p.get('game')) : null;
    const game=requested ? directory.resolve(requested) : null;
    const offset=p.get('offset') ?? '0';
    need(/^(0|[1-9]\d{0,6})$/.test(offset) && (!game || offset==='0'),'invalid_offset');
    // The summary stays shared across all pages and searches.
    const q=text(p.get('q') || '',120,true).toLowerCase();
    need(!q || !game,'invalid_query');
    const snapshot=index(game || 'all', t, ()=>read(game));
    // A running 4.3.56 can still have the old ranking in memory for a minute.
    // It checks both echoed IDs, so adapt this response without mutating cache.
    if (requested && requested!==game && directory.route(requested)===game) {
      return {...snapshot,game:requested,items:snapshot.items.map(row=>({...row,id:requested})),
        matches:snapshot.items.length,nextOffset:null};
    }
    if(game)return {...snapshot,matches:snapshot.items.length,nextOffset:null};
    const data=index(JSON.stringify(['page',q,offset]),t,()=>games(q,Number(offset),snapshot.totals.games));
    return {...snapshot,...data};
  };
}
