import {readFileSync} from 'node:fs';
import {digest} from './contracts.mjs';

const compact = value => value.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
const custom = name => 'custom:'+digest(name.trim().replace(/\s+/gu,' ').toLowerCase());
const stem = name => name.trim().toLowerCase().replace(/\.exe$/, '')
  .replace(/(?:-win(?:64|gdk|32)-shipping|_win(?:64|gdk|32)_shipping|-win64-release)$/, '');

// Only these reviewed, exact historical IDs may route to another group.
// Never construct routing rules from a player's display name or a fuzzy match.
const routes = new Map();
const previous = new Map();
for (const [target, names] of [
  ['catalog:q134465660', ['SilverPalaceClient-Win64-Shipping','SilverPalaceClient-Win64-Shipping.exe','SilverPalaceClient','SilverPalace','Silver Palace','白银之城']],
  ['steam:1285190', ['Borderlands4','Borderlands4.exe']],
  ['steam:2622380', ['nightreign','nightreign.exe']],
]) {
  const ids = [];
  for (const name of names) {
    const id=custom(name);
    routes.set(id,{target,name});
    ids.push(id);
  }
  previous.set(target,ids);
}

// Overlay the small reviewed list on public reads. Neither the administrator's
// directory nor original recipe IDs, names, ratings or revisions are rewritten.
export function legacyRoutes(db) {
  const assigned=db.prepare('SELECT 1 FROM game_keys WHERE id=? OR canonical=? LIMIT 1');
  const redirected=db.prepare('SELECT 1 FROM game_keys WHERE id=? AND canonical<>? LIMIT 1');
  const route=id=>{
    const link=routes.get(id);
    if (!link || assigned.get(id,id) || redirected.get(link.target,link.target)) return id;
    return link.target;
  };
  return {
    route,
    aliases:id=>(previous.get(id) || []).filter(source=>route(source)===id),
    rawName:id=>routes.get(id)?.name,
  };
}

// The Steam app ID is authoritative even when an older directory has a
// different regional translation, or the latest share contains an exe name.
const stores=[
  ['steam:3240220','侠盗猎车手 V 增强版','Grand Theft Auto V Enhanced'],
  ['steam:1938090','使命召唤','Call of Duty'],
  ['steam:1962700','深海迷航 2：异星水域','Subnautica 2'],
  ['steam:3768760','007 初露锋芒','007 First Light'],
  ['steam:2904000','咒语旅团','The Spell Brigade'],
  ['steam:1929610','恶魔学家','Demonologist'],
  ['steam:1285190','无主之地4','Borderlands 4'],
  ['steam:2622380','艾尔登法环 黑夜君临','Elden Ring Nightreign'],
  ['catalog:q134465660','白银之城','Silver Palace'],
];

// Display aliases only. Short engine project codes never create associations.
const programs=[
  ['JX3ClientX64','剑网3','JX Online 3'],
  ['NGR-Win64-Shipping','王者荣耀世界','Honor of Kings: World'],
  ['nightreign','艾尔登法环 黑夜君临','Elden Ring Nightreign'],
  ['Arknights','明日方舟','Arknights'],
];

export function titleIndex({entries,labels=[]}) {
  const byId=new Map(), byEnglish=new Map(), byProgram=new Map(), known=new Set();
  const add=(id,label)=>{
    const key=compact(label.original);
    if (!key) return;
    const existing=byEnglish.get(key);
    if (existing===undefined) byEnglish.set(key,{id,label});
    else if (existing && existing.id!==id) byEnglish.set(key,null);
  };
  const preferred=new Map(stores.map(([key,name,original])=>[key,{name,original}]));
  for (const {id,zh,en,keys=[]} of [...entries,...labels]) {
    if (known.has(id) || !/\p{Script=Han}/u.test(zh)) continue;
    known.add(id);
    const catalog='catalog:'+id.toLowerCase();
    const label=preferred.get(catalog) || keys.map(key=>preferred.get(key)).find(Boolean) || {name:zh,original:en};
    add(catalog,label);
    // A display-only label can be used for an exact name, never as a store key.
    if (keys.length) for (const key of [catalog,...keys]) byId.set(key,label);
    const code=custom(zh);
    byId.set(code,byId.has(code)?null:label);
  }
  for (const [id,label] of preferred) {
    if (!byId.has(id)) add(id,label);
    byId.set(id,label);
  }
  for (const [program,name,original] of programs)
    byProgram.set(program.toLowerCase(),{name,original});
  const lookup=(id,raw,original='')=>{
    // Existing reviewed Chinese/English pairs outrank automatic translation.
    if (original && /\p{Script=Han}/u.test(raw) && !preferred.has(id)) return;
    const stable=byId.get(id);
    if (stable) return stable;
    if (!id.startsWith('custom:') || custom(raw)!==id) return;
    const exact=byProgram.get(raw.trim().toLowerCase().replace(/\.exe$/,''));
    if (exact) return exact;
    // Match a full, distinctive title as in the desktop library. Preserve
    // sequel/edition numbers and decline ambiguous names and generic clients.
    const key=compact(stem(raw));
    const base=byEnglish.has(key) ? key : key.replace(/(?:client64|client|game)$/,'');
    if (base.length<10 || /^(?:gameclient64|gamelauncher|crashreport|unrealgame|startgame)$/.test(base)) return;
    return byEnglish.get(base)?.label;
  };
  return lookup;
}

export const publicTitle=titleIndex(JSON.parse(readFileSync(new URL('./game-directory.json',import.meta.url),'utf8')));

export function titleFilter(query) {
  const key=compact(stem(query));
  const base=key.replace(/(?:client64|client|game)$/,'');
  const alias=query ? publicTitle(custom(query),query) : undefined;
  return row=>[row.name,row.original,row.id].some(s=>s.toLowerCase().includes(query))
    || (key.length>0 && [row.name,row.original].some(s=>compact(s).includes(key)))
    || (base.length>=10 && compact(row.original)===base)
    || (alias && alias.name===row.name);
}
