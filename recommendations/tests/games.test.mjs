import {test} from 'node:test';
import assert from 'node:assert/strict';
import {randomUUID,randomBytes} from 'node:crypto';
import {readFileSync,mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {openStore} from '../src/store.mjs';
import {createApi} from '../src/api.mjs';
import {gameDirectory} from '../src/games.mjs';
import {publicTitle,titleIndex} from '../src/cloud-titles.mjs';
import {digest,recipe} from '../src/contracts.mjs';
const entries=[{id:'Q1',zh:'示例游戏',en:'Example Game',keys:['steam:100','gog:200','epic_slug:example']},{id:'Q2',zh:'示例游戏 2',en:'Example Game 2',keys:['steam:101']}];
function fixture(t){
  const db=openStore(':memory:');t.after(()=>db.close());
  const api=createApi(db,{secret:'test-only'.repeat(5),now:()=>1800000000,sendCode:async()=>{throw Error('No mail in matching tests');},adminEmail:'admin@example.com',games:entries});
  const user=(name)=>{const token=randomBytes(32).toString('base64url'),id=randomUUID();db.prepare('INSERT INTO users(id,email,created) VALUES(?,?,?)').run(id,name+'@example.com',1);db.prepare('INSERT INTO sessions VALUES(?,?,?)').run(digest(token),id,1900000000);return {id,token};};
  const call=(method,path,body,who,version='4')=>api({method,url:new URL(path,'http://localhost'),body,headers:{'x-rtxfg-feedback':version,...(who?{authorization:'Bearer '+who.token}:{})}});
  return {db,call,owner:user('owner'),reader:user('reader'),admin:user('admin')};
}
const content=(id='gog:200',name='示例游戏')=>({schema:1,game:{id,name},title:'我的方案',notes:'DX12',scheme:'dlssg-transfusion-1.4.5.3',patchVersion:'1.1.4',entries:['dxgi.dll'],renderer:'dx12',gpuModel:'RTX 3060',driver:'581.80',gpuAlias:'unchanged',neuralRuntime:'none',platform:'gog',edition:'1.2'});
const post=(f,c=content())=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},f.owner);
const rejects=(promise,code)=>assert.rejects(promise,e=>e.message===code);
const manual=name=>'custom:'+digest(name.toLowerCase());
test('cloud names use both desktop dictionaries, exact suffixes and distinct editions',()=>{
  for (const [name,zh,en] of [
    ['SilverPalaceClient-Win64-Shipping','白银之城','Silver Palace'],
    ['SilverPalaceClient_WinGDK_Shipping.EXE','白银之城','Silver Palace'],
    ['AzurPromilia','蓝色星原：旅谣','Azur Promilia'],
    ['AzurPromiliaClient64-Win64-Release.exe','蓝色星原：旅谣','Azur Promilia'],
    ['007FirstLight','007 初露锋芒','007 First Light'],
    ['Borderlands4.exe','无主之地4','Borderlands 4'],
    ['JX3ClientX64','剑网3','JX Online 3'],
    ['NGR-Win64-Shipping.exe','王者荣耀世界','Honor of Kings: World'],
  ]) assert.deepEqual(publicTitle(manual(name),name),{name:zh,original:en});
  assert.deepEqual(publicTitle('steam:2904000','Win64'),{name:'咒语旅团',original:'The Spell Brigade'});
  assert.equal(publicTitle('steam:3240220','GTA V').original,'Grand Theft Auto V Enhanced');
  for (const name of ['Client-Win64-Shipping','CrashReport','SilverPalaceServer-Win64-Shipping',
    'AzurPromilia2','SilverPalaceDemo','SilverPalaceClient-Win64-Shipping_Backup','Lumin'])
    assert.equal(publicTitle(manual(name),name),undefined);
  assert.equal(publicTitle('steam:100','SilverPalace'),undefined);
  assert.equal(publicTitle(manual('Other'),'SilverPalace'),undefined);
  const lookup=titleIndex({entries:[
    {id:'Q1',zh:'主游戏',en:'The Unique Game',keys:['steam:777']},
    {id:'Q2',zh:'另一游戏',en:'TheUniqueGame',keys:['steam:778']},
    {id:'Q3',zh:'续集',en:'The Unique Game 2',keys:['steam:779']}]});
  assert.equal(lookup(manual('TheUniqueGame'),'TheUniqueGame'),undefined);
  assert.equal(lookup(manual('TheUniqueGame2.exe'),'TheUniqueGame2.exe').name,'续集');
});
test('old Silver Palace IDs show one cloud row and all cards, without rewriting custom IDs',async t=>{
  const f=fixture(t),canonical='catalog:q134465660',name='SilverPalaceClient-Win64-Shipping',source=manual(name);
  const before=f.db.prepare('SELECT * FROM game_keys ORDER BY id').all();
  const old=await post(f,content(source,name)), current=await post(f,content(canonical,'白银之城'));
  const read=(parameters='')=>f.call('GET','/v1/discover'+parameters);
  const route='/v1/recipes/'+old.id;
  await f.call('PUT',route+'/vote?game='+canonical,{revision:1,value:1},f.reader);
  await f.call('POST',route+'/installs',{operation:randomUUID()});
  const board=await read(), item=board.items[0];
  assert.deepEqual(board.totals,{games:1,players:1,recipes:2,likes:1,downloads:1});
  assert.equal(item.id,canonical);
  assert.equal(item.name,'白银之城');
  assert.equal(item.original,'Silver Palace');
  assert.deepEqual(item.keys,[canonical,source]);
  for(const q of ['白银之城','silver palace','SilverPalace',name])
    assert.deepEqual((await read('?q='+encodeURIComponent(q))).items,[item]);
  for(const id of [source,canonical]){
    const detail=await read('?game='+id);
    assert.equal(detail.game,id);
    assert.equal(detail.items[0].id,id);
    assert.equal(detail.picks.length,2);
    const cards=await f.call('GET','/v1/recipes?game='+id,null,null,'16');
    assert.equal(cards.total,2);
    for(const card of cards.items){
      assert.equal(card.content.game.id,id);
      recipe(card.content);
    }
    assert.equal((await f.call('GET','/v1/recipes?game='+id,null,null,'3')).total,1);
  }
  const asCanonical=await f.call('GET',route+'?game='+canonical,null,f.owner);
  const result=await f.call('PUT',route+'?game='+canonical,{revision:1,content:{...asCanonical.content,notes:'新参数'}},f.owner);
  assert.equal(result.likes,1);
  const row=f.db.prepare('SELECT game,content FROM recipes WHERE id=?').get(old.id);
  assert.equal(row.game,source);
  assert.deepEqual(JSON.parse(row.content).game,{id:source,name});
  assert.deepEqual(f.db.prepare('SELECT * FROM game_keys ORDER BY id').all(),before);
  f.db.prepare("UPDATE recipes SET status='hidden' WHERE id=?").run(current.id);
  assert.deepEqual((await read()).items[0].keys,[source]);
  assert.equal((await read('?game='+canonical)).picks.length,1);
  f.db.prepare('UPDATE users SET blocked=1 WHERE id=?').run(f.owner.id);
  assert.equal((await read()).items.length,0);
});
test('a name translation alone never creates a cross-store group or masks an admin decision',async t=>{
  const f=fixture(t),name='SilverPalaceClient-Win64-Shipping',id=manual(name);
  await post(f,content(id,name));
  await post(f,content('catalog:q134465660','白银之城'));
  await post(f,content('steam:100','SilverPalace'));
  await post(f,content(manual('SilverPalace2'),'SilverPalace2'));
  const listing=()=>f.call('GET','/v1/discover');
  assert.equal((await listing()).totals.games,3);
  const plan=await f.call('GET','/v1/admin/game-associations/preview?source='+id+'&target=steam:100',null,f.admin);
  await f.call('POST','/v1/admin/game-associations',{source:id,target:'steam:100',revision:plan.revision},f.admin);
  const items=(await listing()).items;
  assert.equal(items.find(x=>x.id==='steam:100').recipes,2);
  assert.equal(items.find(x=>x.id==='catalog:q134465660').recipes,1);
  assert.equal((await f.call('GET','/v1/recipes?game='+id)).total,2);
  const {revision}=await f.call('GET','/v1/admin/games',null,f.admin);
  await f.call('POST','/v1/admin/game-associations/undo',{revision},f.admin);
  assert.equal((await listing()).items.find(x=>x.id==='catalog:q134465660').recipes,2);
});
test('Reviewed cross-store IDs share results, actions retain context, legacy clients retain exact scope',async t=>{
  const f=fixture(t),r=await post(f),path='/v1/recipes/'+r.id;
  const page=await f.call('GET','/v1/recipes?game=steam:100');assert.equal(page.total,1);assert.equal(page.items[0].content.game.id,'steam:100');assert.equal(page.items[0].content.platform,'gog');
  assert.equal((await f.call('GET','/v1/recipes?game=steam:101')).total,0);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:100',null,null,'3')).total,0);
  const legacy=await f.call('GET',path,null,null,'3');assert.ok(!('platform' in legacy.content));assert.ok(!('edition' in legacy.content));
  const voted=await f.call('PUT',path+'/vote?game=steam:100',{revision:1,value:1},f.reader);assert.equal(voted.likes,1);assert.equal(voted.content.game.id,'steam:100');
  const edit=await f.call('PUT',path+'?game=steam:100',{revision:1,content:{...page.items[0].content,notes:'编辑后仍保留评价'}},f.owner);assert.equal(edit.likes,1);assert.equal(edit.revision,2);assert.equal(f.db.prepare('SELECT game FROM recipes WHERE id=?').get(r.id).game,'gog:200');
  await rejects(f.call('PUT',path+'/vote?game=steam:101',{revision:2,value:-1},f.reader),'game_mismatch');assert.equal((await f.call('GET',path)).likes,1);
  const oldEdit=await f.call('PUT',path,{revision:2,content:{...legacy.content,notes:'旧客户端编辑'}},f.owner,'3');assert.ok(!oldEdit.content.platform);assert.equal(JSON.parse(f.db.prepare('SELECT content FROM recipes WHERE id=?').get(r.id).content).platform,'gog');
});
test('Aliases share the five-item quota and cannot leak hidden game activity',async t=>{
  const f=fixture(t);for(let i=0;i<5;i++)await post(f,content(i%2?'gog:200':'steam:100'));
  await rejects(post(f,content('epic_slug:example')),'five_recipes_per_game');
  f.db.exec("UPDATE recipes SET status='hidden'");
  const results=await f.call('GET','/v1/games?q=Example');assert.equal(results.items.find(i=>i.id==='steam:100').recipes,0);
  assert.equal((await f.call('GET','/v1/admin/games?q=Example',null,f.admin)).items.find(i=>i.id==='steam:100').recipes,5);
});
test('Player names are review leads, admin grouping is reversible and preserves ownership, feedback and moderation',async t=>{
  const f=fixture(t),name='Example title from player',id='custom:'+digest(name.toLowerCase());
  const r=await post(f,content(id,name)),path='/v1/recipes/'+r.id;
  await f.call('PUT',path+'/vote',{revision:1,value:1},f.reader);
  await post(f,content('steam:101','示例游戏 2'));
  assert.equal((await f.call('GET','/v1/recipes?game=steam:100')).total,0);
  const preview='/v1/admin/game-associations/preview?'+new URLSearchParams({source:id,target:'steam:100'});
  await rejects(f.call('GET',preview,null,f.reader),'admin_required');
  const plan=await f.call('GET',preview,null,f.admin),body={source:id,target:'steam:100',revision:plan.revision};
  await f.call('POST','/v1/admin/game-associations',body,f.admin);
  const linked=await f.call('GET','/v1/recipes?game=steam:100');assert.equal(linked.total,1);assert.equal(linked.items[0].id,r.id);assert.equal(linked.items[0].likes,1);assert.equal(linked.items[0].author,f.owner.id);
  const original=await f.call('GET','/v1/recipes?game='+id);assert.equal(original.items[0].content.game.name,name);recipe(original.items[0].content);
  await rejects(f.call('POST','/v1/admin/game-associations',body,f.admin),'mapping_changed');
  await f.call('POST','/v1/admin/moderate',{id:r.id,action:'hide',revision:1},f.admin);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:100')).total,0);
  const state=await f.call('GET','/v1/admin/games',null,f.admin);
  await f.call('POST','/v1/admin/game-associations/undo',{revision:state.revision},f.admin);
  assert.equal(f.db.prepare('SELECT status FROM recipes WHERE id=?').get(r.id).status,'hidden');
  assert.equal((await f.call('GET','/v1/recipes?game=steam:100&mine=1',null,f.owner)).total,0);
  assert.equal((await f.call('GET','/v1/recipes?game='+id+'&mine=1',null,f.owner)).items[0].likes,1);
  await rejects(f.call('POST','/v1/admin/game-associations/undo',{revision:state.revision},f.admin),'mapping_changed');
});
test('Catalog refresh preserves manual mappings; newer catalog changes disable stale undo',t=>{
  const db=openStore(':memory:');t.after(()=>db.close());let g=gameDirectory(db,entries);
  const p=g.preview('steam:101','steam:100');g.merge({source:p.source.id,target:p.target.id,revision:p.revision},'admin',1);
  g=gameDirectory(db,entries);assert.equal(g.resolve('steam:101'),'steam:100');
  const rev=g.history().revision;
  g=gameDirectory(db,[...entries,{id:'Q3',zh:'新游戏',en:'New game',keys:['steam:300']}]);assert.equal(g.resolve('steam:101'),'steam:100');
  assert.throws(()=>g.undo({revision:rev},'admin',2),/mapping_changed/);
  assert.throws(()=>g.undo({revision:g.history().revision},'admin',2),/mapping_not_reversible/);
});
test('Bundled directory is reproducible, valid and matches the client name catalog',t=>{
  const bundle=JSON.parse(readFileSync(new URL('../src/game-directory.json',import.meta.url),'utf8'));
  const source=JSON.parse(readFileSync(new URL('../../rust/assets/game-names.json',import.meta.url),'utf8'));
  assert.deepEqual(bundle.entries,source.entries);
  assert.deepEqual(bundle.labels,JSON.parse(readFileSync(new URL('../../rust/assets/game-labels.json',import.meta.url),'utf8')).entries);
  const db=openStore(':memory:');t.after(()=>db.close());const g=gameDirectory(db,bundle.entries);
  assert.equal(g.search('鸣潮')[0].id,'steam:3513350');assert.ok(g.search('Example').length<=20);
  assert.throws(()=>recipe({...content(),edition:'C:/Users/private'}));
});
test('Schema-three migration leaves posts and feedback unchanged',t=>{
  const dir=mkdtempSync(join(tmpdir(),'rtxfg-games-'));t.after(()=>rmSync(dir,{recursive:true,force:true}));const file=join(dir,'test.sqlite');let db=openStore(file);
  db.exec("INSERT INTO users VALUES('author','a@example.com',0,1);DROP TABLE game_keys;DROP TABLE game_mapping_changes;ALTER TABLE recipes DROP COLUMN created;PRAGMA user_version=3;");db.close();
  db=openStore(file);assert.equal(db.prepare('PRAGMA user_version').get().user_version,5);assert.equal(db.prepare('SELECT COUNT(*) n FROM users').get().n,1);db.close();
});
