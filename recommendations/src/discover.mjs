import {digest, gameId, need, text} from './contracts.mjs';
import {publicIndex} from './feed.mjs';
import {ranking} from './store.mjs';
import {chooseIcon} from './game-icons.mjs';

const pageSize = 100;
const counts = () => ({recipes:0, downloads:0, likes:0});
const line = s=>s.replace(/[\s\p{Cc}]+/gu,' ').trim();
// Group public hardware labels. Do not return a free-form GPU/driver string.
function family(model) {
  const name=String(model).toUpperCase();
  const nvidia=/\bRTX\s*([2-5]0)\d{2}(?!\d)/.exec(name);
  if (nvidia) return 'RTX '+nvidia[1];
  if (/\bGTX\s*\d/.test(name)) return 'GTX';
  if (/\bRADEON\b|\bRX\s*\d{3,4}/.test(name)) return 'Radeon';
  if (/\bARC\b/.test(name)) return 'Intel Arc';
  return 'other';
}
const add = (bucket, row) => {
  bucket.recipes++;
  bucket.downloads += row.downloads;
  bucket.likes += row.likes;
};
const hot = (a, b) => b.downloads-a.downloads || b.likes-a.likes ||
  b.recipes-a.recipes || a.id.localeCompare(b.id);

// No viewer identity, profile links, comments, email addresses or machine data.
// A fresh read and the public feed use the same visibility and revision rules.
// Select directly from public rows: the admin directory can contain hidden names.
export function discoverReader(db, directory) {
  const index = publicIndex(db, 1024*1024);
  const sql = `SELECT r.author, r.game, r.updated, r.id,
    (SELECT i.hash FROM recipe_icons i WHERE i.recipe=r.id) AS icon, coalesce(r.created,r.updated) AS firstSeen,
    coalesce(k.canonical,r.game) AS canonical,
    coalesce(g.name,k.name,json_extract(r.content,'$.game.name')) AS name,
    coalesce(g.original,k.original,'') AS original,
    json_extract(r.content,'$.scheme') AS scheme,
    json_extract(r.content,'$.gpuModel') AS model,
    coalesce(n.nickname,json_extract(r.content,'$.authorName'),'') AS nickname,
    coalesce(a.avatar,0) AS avatar,
    ${ranking.downloads} AS downloads, ${ranking.likes} AS likes`;
  const scope = ` FROM recipes r JOIN users author ON author.id=r.author
    LEFT JOIN user_nicknames n ON n.user=r.author
    LEFT JOIN user_avatars a ON a.user=r.author
    LEFT JOIN game_keys k ON k.id=r.game LEFT JOIN game_keys g ON g.id=k.canonical
    WHERE r.status='visible' AND author.blocked=0`;
  const overview = db.prepare(sql + scope);
  const details = db.prepare(sql + `,json_extract(r.content,'$.title') AS title` + scope +
    ' AND r.game IN (SELECT value FROM json_each(?))');
  function read(game) {
    const games=new Map(), authors=new Map(), schemes=new Map(), graphics=new Map(), picks=[];
    const totals=counts();
    const rows = game ? details.iterate(JSON.stringify(directory.ids(game))) : overview.iterate();
    for (const row of rows) {
      const id=row.canonical, gpu=family(row.model);
      if (!games.has(id)) games.set(id, {id, name:line(row.name), original:line(row.original),
        keys:new Set(), players:new Set(), icons:new Map(), ...counts(), updatedAt:0});
      const entry=games.get(id);
      if(row.icon) {
        const candidate=entry.icons.get(row.icon) ?? {hash:row.icon,authors:new Set(),first:row.firstSeen};
        candidate.authors.add(row.author);
        candidate.first=Math.min(candidate.first,row.firstSeen);
        entry.icons.set(row.icon,candidate);
      }
      entry.players.add(row.author);
      if (entry.keys.size<24) entry.keys.add(row.game);
      if (row.updated>entry.updatedAt) {
        entry.updatedAt=row.updated;
        entry.name=line(row.name);
      }
      if (!authors.has(row.author)) authors.set(row.author, {id:digest(row.author).slice(0,10),
        name:'', avatar:row.avatar<=148?row.avatar:0, games:new Set(), ...counts(), updatedAt:0});
      const author=authors.get(row.author);
      author.games.add(id);
      if (row.updated>author.updatedAt) {
        author.updatedAt=row.updated;
        author.name=line(row.nickname);
      }
      if (!schemes.has(row.scheme)) schemes.set(row.scheme, {id:row.scheme,...counts()});
      if (!graphics.has(gpu)) graphics.set(gpu, {id:gpu,...counts()});
      for (const bucket of [totals,entry,author,schemes.get(row.scheme),graphics.get(gpu)]) add(bucket,row);
      if (game) {
        picks.push({id:row.id,title:line(row.title),scheme:row.scheme,downloads:row.downloads,likes:row.likes,updatedAt:row.updated});
        picks.sort((a,b)=>b.downloads-a.downloads || b.updatedAt-a.updatedAt || a.id.localeCompare(b.id));
        if (picks.length>10) picks.pop();
      }
    }
    return {
      schema:1, game, totals:{...totals, games:games.size, players:authors.size},
      items:[...games.values()].sort(hot).map(({keys,players,icons,...row},i)=>
        ({...row,rank:i+1,keys:[...keys].sort(),players:players.size,icon:chooseIcon(icons)})),
      players:[...authors.values()].sort(hot).slice(0,10).map(({games,updatedAt,...row})=>
        ({...row,games:games.size,avatar:row.avatar || parseInt(row.id.slice(0,2),16)%48+1})),
      schemes:[...schemes.values()].sort((a,b)=>b.recipes-a.recipes || hot(a,b)), picks,
      graphics:[...graphics.values()].sort((a,b)=>b.recipes-a.recipes || hot(a,b)),
    };
  }
  return (url,t) => {
    const p=url.searchParams;
    const game=p.has('game') ? directory.resolve(gameId(p.get('game'))) : null;
    const offset=p.get('offset') ?? '0';
    need(/^(0|[1-9]\d{0,6})$/.test(offset) && (!game || offset==='0'),'invalid_offset');
    // Page slicing follows the aggregate, so an arbitrary offset cannot force
    // repeated site-wide ranking queries or grow the cache.
    const q=text(p.get('q') || '',120,true).toLowerCase();
    need(!q || !game,'invalid_query');
    const snapshot=index(game || 'all', t, ()=>read(game));
    const items=q ? snapshot.items.filter(r=>[r.name,r.original,r.id].some(s=>s.toLowerCase().includes(q))) : snapshot.items;
    const end=Number(offset)+pageSize;
    return {...snapshot,items:items.slice(Number(offset),end),matches:items.length,
      nextOffset:end<items.length ? end:null};
  };
}
