import {test} from 'node:test';
import {mkdtempSync,rmSync} from 'node:fs';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {randomUUID} from 'node:crypto';
import assert from 'node:assert/strict';
import {createApi} from '../src/api.mjs';
import {digest} from '../src/contracts.mjs';
import {openStore,transaction,deleteRecipe} from '../src/store.mjs';

const now=1800000000;
const options={secret:randomUUID(),now:()=>now,adminEmail:'admin@example.invalid',sendCode:async()=>{}};
const headers={'x-rtxfg-feedback':'16','x-rtxfg-recipe-installs':'1','x-rtxfg-yanyun-nr':'1',
  accept:'application/json, application/vnd.rtxfg.cards-v2+json'};
const author=randomUUID(),viewer=randomUUID(),admin=randomUUID(),token='j'.repeat(43);
function users(db) {
  for(const [id,name] of [[author,'author'],[viewer,'viewer'],[admin,'admin']])
    db.prepare('INSERT INTO users VALUES(?,?,0,?)').run(id,name+'@example.invalid',now);
  db.prepare('INSERT INTO sessions VALUES(?,?,?)').run(digest(token),admin,now+7200);
}
function insert(db,owner,game,name,title,updated,status='visible') {
  const id=randomUUID();
  const content={schema:1,game:{id:game,name},title,notes:'private review text',scheme:'dlssg-transfusion-1.4.5.3',
    gpuModel:'RTX 3070',entries:['dxgi.dll'],driver:'581.80',renderer:'dx12',patchVersion:'1.1.4',gpuAlias:'unchanged',neuralRuntime:'none'};
  db.prepare('INSERT INTO recipes(id,author,game,status,updated,created,submission,content) VALUES(?,?,?,?,?,?,?,?)')
    .run(id,owner,game,status,updated,updated,randomUUID(),JSON.stringify(content));
  return id;
}
const call=(api,path)=>api({method:'GET',url:new URL('/v1/'+path,'http://localhost'),
  headers:path.startsWith('admin/')?{...headers,authorization:'Bearer '+token}:headers});

test('rank snapshots and private review reconcile across edits, aliases, blocks and writes from a rolled-back process',async t=>{
  const dir=mkdtempSync(join(tmpdir(),'rank-rebuild-'));
  const file=join(dir,'synthetic.db'),db=openStore(file),writer=openStore(file);
  t.after(()=>{writer.close();db.close();rmSync(dir,{recursive:true,force:true});});
  users(db);
  const game='steam:10001',alias='gog:20002';
  const a=insert(db,author,game,'Group','Plan 1',now-10);
  const b=insert(db,author,alias,'Alias','Plan 2',now-7);
  const c=insert(db,viewer,game,'Group','Plan 3',now-1);
  const hidden=insert(db,viewer,alias,'Not public','Plan H',now,'hidden');
  const image=Buffer.alloc(16384,231),hash=digest(image);
  db.prepare('INSERT INTO recipe_icons VALUES(?,?,?)').run(c,hash,image);
  db.prepare('INSERT INTO likes VALUES(?,1,?)').run(a,viewer);
  db.prepare('INSERT INTO recipe_installs VALUES(?,?)').run(c,randomUUID());
  const api=createApi(db,options);
  const board=()=>call(api,'discover');
  const compare=async()=>{
    // Rebuild from authoritative tables only, not the incremental projections.
    const clean=openStore(':memory:');
    try {
      clean.prepare('ATTACH DATABASE ? AS previous').run(file);
      for(const table of ['users','user_avatars','user_links','user_nicknames','sessions','game_keys','recipes','likes','dislikes','reports','recipe_icons','recipe_installs'])
        clean.exec('INSERT INTO main.'+table+' SELECT * FROM previous.'+table);
      clean.exec('DETACH DATABASE previous');
      const expected=createApi(clean,options);
      for(const route of ['discover','discover?game='+alias,'discover?game='+game,'discover?q=Group','games?q=Group',
        'recipes?game='+game,'recipes?game='+alias+'&sort=downloads','admin/recipes?filter=duplicates','admin/recipes?filter=reported','admin/recipes?filter=hidden'])
        assert.deepEqual(await call(api,route),await call(expected,route),route);
      assert.equal(db.prepare('SELECT count(*) n FROM rank_queue').get().n,0);
      assert.equal(db.prepare('PRAGMA quick_check').get().quick_check,'ok');
    } finally {clean.close();}
  };
  await compare();
  assert.equal((await board()).totals.players,2);
  assert.equal((await board()).items.find(g=>g.id===game).icon,hash);
  assert.ok(!JSON.stringify(await board()).includes('Not public'));
  writer.prepare('INSERT INTO game_keys VALUES(?,?,?,?)').run(alias,game,'Group','Original');
  const install=(id,operation)=>api({method:'POST',url:new URL('/v1/recipes/'+id+'/installs','http://localhost'),
    headers,body:{operation}});
  const operation=randomUUID();
  await install(b,operation);
  await install(b,operation);
  assert.equal((await call(api,'recipes/'+b)).downloads,1);
  writer.prepare('INSERT INTO recipe_installs VALUES(?,?)').run(b,randomUUID());
  assert.equal((await call(api,'recipes/'+b)).downloads,2);
  await install(b,randomUUID());
  assert.equal((await call(api,'recipes/'+b)).downloads,3);
  await compare();
  const vote=(id,body,route='vote')=>api({method:'PUT',headers:{...headers,authorization:'Bearer '+token},
    url:new URL('/v1/recipes/'+id+'/'+route,'http://localhost'),body:{revision:1,...body}});
  // Mix a prior writer's dirty keys with current feedback. Neither a duplicate
  // vote nor a legacy /like withdrawal may erase a separate negative vote.
  writer.prepare('INSERT INTO recipe_installs VALUES(?,?)').run(b,randomUUID());
  writer.prepare('INSERT INTO likes VALUES(?,1,?)').run(b,viewer);
  const up=await vote(b,{value:1});
  assert.equal(up.likes,2);assert.equal(up.downloads,4);assert.ok(up.liked);
  await compare();
  const epoch=()=>db.prepare('SELECT epoch FROM rank_state').get().epoch;
  const beforeRetry=epoch();
  assert.deepEqual(await vote(b,{value:1}),up);
  assert.equal(epoch(),beforeRetry);
  const down=await vote(b,{value:-1});
  assert.equal(down.likes,1);assert.equal(down.dislikes,1);assert.ok(down.disliked);
  assert.deepEqual(await vote(b,{liked:false},'like'),down);
  await compare();
  assert.deepEqual(await vote(b,{liked:true},'like'),up);
  const reset=await vote(b,{value:0});
  assert.equal(reset.likes,1);assert.equal(reset.dislikes,0);
  writer.prepare('DELETE FROM likes WHERE recipe=? AND user=?').run(b,viewer);
  await compare();
  writer.prepare('DELETE FROM recipe_installs WHERE recipe=?').run(b);
  await compare();
  assert.equal((await board()).totals.games,1);
  assert.equal((await board()).items[0].players,2);
  assert.equal((await call(api,'admin/recipes?filter=duplicates')).total,4);
  writer.prepare('UPDATE users SET blocked=1 WHERE id=?').run(viewer);
  await assert.rejects(install(c,randomUUID()),e=>e.status===410);
  await compare();
  const blocked=await board();
  assert.equal(blocked.totals.likes,0);assert.equal(blocked.totals.players,1);
  assert.equal(blocked.items[0].icon,undefined);assert.equal(blocked.totals.downloads,0);
  writer.prepare('UPDATE users SET blocked=0 WHERE id=?').run(viewer);
  writer.prepare("INSERT INTO user_nicknames VALUES(?,'Neo')").run(viewer);
  writer.prepare('INSERT INTO user_avatars VALUES(?,88)').run(viewer);
  writer.prepare('INSERT INTO reports(recipe,user,reason,created) VALUES(?,?,?,?)').run(b,viewer,'review',now);
  writer.prepare("UPDATE recipes SET revision=revision+1,content=json_set(content,'$.renderer','vulkan') WHERE id=?").run(a);
  await compare();
  assert.equal((await board()).totals.likes,0);
  assert.equal((await board()).players[0].name,'Neo');
  writer.prepare('DELETE FROM game_keys WHERE id=?').run(alias);
  writer.prepare("UPDATE recipes SET status='hidden' WHERE id=?").run(c);
  transaction(writer,()=>deleteRecipe(writer,hidden,now));
  await compare();
  const old=await board();
  assert.throws(()=>transaction(writer,()=>{deleteRecipe(writer,b,now);throw Error('cancel');}),/cancel/);
  assert.deepEqual(await board(),old);
  for(const id of [a,b,c])transaction(writer,()=>deleteRecipe(writer,id,now));
  await compare();
  assert.deepEqual((await board()).totals,{recipes:0,downloads:0,likes:0,players:0,games:0});
});

test('an old hidden label cannot replace the name of a public unlisted game',async t=>{
  const db=openStore(':memory:');t.after(()=>db.close());
  users(db);
  const game='steam:56123459';
  insert(db,author,game,'Hidden data','Hidden',now,'hidden');
  insert(db,viewer,game,'Public name','Open',now-10);
  const api=createApi(db,options);
  assert.equal((await call(api,'games?q=Public')).items[0].name,'Public name');
  assert.equal((await call(api,'recipes?game='+game)).items[0].content.game.name,'Public name');
});

test('failed rank updates roll back receipts, their limits, and user feedback together',async t=>{
  const db=openStore(':memory:');t.after(()=>db.close());
  users(db);
  const id=insert(db,author,'steam:22222','Trial','Example',now);
  const api=createApi(db,options);
  const send=(route,method,body)=>api({method,body,url:new URL('/v1/recipes/'+id+'/'+route,'http://localhost'),
    headers:{...headers,authorization:'Bearer '+token}});
  const operation=randomUUID();
  const install=()=>send('installs','POST',{operation});
  const vote=()=>send('vote','PUT',{value:1,revision:1});
  const original=await call(api,'discover');
  db.exec("CREATE TEMP TRIGGER reject_test BEFORE UPDATE ON rank_counts WHEN NEW.kind='total' BEGIN SELECT RAISE(ABORT,'test interruption'); END");
  await assert.rejects(install(),/test interruption/);
  await assert.rejects(vote(),/test interruption/);
  for(const table of ['likes','rank_queue','recipe_installs'])
    assert.equal(db.prepare('SELECT COUNT(*) n FROM '+table).get().n,0);
  const charged=db.prepare("SELECT COALESCE(SUM(count),0) n FROM limits WHERE key LIKE 'install:%'");
  assert.equal(charged.get().n,0);
  assert.deepEqual(await call(api,'discover'),original);
  db.exec('DROP TRIGGER reject_test');
  await install();await install();await vote();await vote();
  assert.equal(charged.get().n,1);
  const {totals}=await call(api,'discover');
  assert.equal(totals.downloads,1);assert.equal(totals.likes,1);
  assert.equal(db.prepare('PRAGMA quick_check').get().quick_check,'ok');
});

test('paged cloud browsing keeps full totals and global ranks, unrelated authentication work does not evict the snapshot',async t=>{
  const db=openStore(':memory:');t.after(()=>db.close());
  users(db);
  for(let i=0;i<234;i++)insert(db,author,'steam:'+(123000+i),'Title '+i,'Plan '+i,now-i);
  const api=createApi(db,options);
  const first=await call(api,'discover'),next=await call(api,'discover?offset=100');
  assert.equal(first.matches,234);assert.equal(first.nextOffset,100);
  assert.equal(next.items[0].rank,101);
  const end=await call(api,'discover?offset=200');
  assert.equal(end.items.length,34);assert.equal(end.nextOffset,null);
  assert.equal((await call(api,'discover?offset=5000000')).items.length,0);
  const search=await call(api,'discover?q=Title%201&offset=100');
  assert.equal(search.matches,111);assert.equal(search.items.length,11);
  assert.ok(search.items.every(r=>r.rank>100));
  const version=()=>db.prepare('SELECT epoch FROM rank_state').get().epoch;
  const before=version();
  await api({method:'POST',url:new URL('http://localhost/v1/auth/code'),body:{email:'new@example.invalid'}});
  assert.equal(version(),before);assert.deepEqual(await call(api,'discover'),first);
});
