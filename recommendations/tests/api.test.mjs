import { test } from 'node:test';
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { openStore } from '../src/store.mjs';
import { createApi } from '../src/api.mjs';
import { configuredMailLimit, mailUsage } from '../src/auth.mjs';
import { httpServer } from '../src/http.mjs';
import { recipe, digest } from '../src/contracts.mjs';
import { gpuModels } from '../src/gpu-models.mjs';

const content=()=>({schema:1,game:{id:'steam:292030',name:'巫师 3'},title:'DX12 推荐',notes:'先关闭游戏再安装。',
  scheme:'dlssg-transfusion-1.4.5.3',patchVersion:'1.1.4',entries:['dxgi.dll'],renderer:'dx12',gpuModel:'NVIDIA GeForce RTX 3060',driver:'581.80',gpuAlias:'unchanged',neuralRuntime:'none'});
const shared=()=>({...content(),patchVersion:'1.4.2',presets:{schema:1,profile:'rtx_encore_json_v4',values:{nrIntensity:'0.5',nrEnabled:'0'},defaults:{nrIntensity:'1',nrEnabled:'0'}}});
const complete=()=>({...shared(),runtimes:{schema:1,components:[{kind:'sr',source:'game',versions:['310.9.16.0']},{kind:'nr',source:'game',versions:['310.9.16.0']}]}});

test('MFG 1.8.2 quality and host settings require a matching recipient, including cached rankings',async t=>{
  const f=fixture(t), user=await f.login();
  const old={'x-rtxfg-renodx':'1','x-rtxfg-renodx-21':'1','x-rtxfg-yanyun-nr':'1',
    accept:'application/vnd.rtxfg.mfg180+json, application/vnd.rtxfg.mfg-asi-v1+json'};
  const next={...old,accept:old.accept+', application/vnd.rtxfg.mfg182-v1+json'};
  const get=(url,h)=>f.call('GET',url,null,user.token,'ip',16,h);
  const post=(body,h)=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:body},user.token,'ip',16,h);
  const v181={...content(),scheme:'rtx40mfg-1.3.3-hf2',patchVersion:'1.8.1',entries:['version.dll']};
  const standalone={...v181,patchVersion:'1.8.2',presets:{schema:1,profile:'rtxmfg_universal_133',
    values:{rtx_feed_quality:'dynamic'},defaults:{rtx_feed_quality:'performance'}}};
  const values={rtx_dlss_quality:'7',rtx_dlss_low:'46',rtx_dlss_high:'88',rtx_asi_output:'DLSSG',
    rtx_asi_live:'true',rtx_asi_overlap:'aftercapture',rtx_asi_overlap_max:'4'};
  const draft={...standalone,entries:['OptiScaler/plugins/MFGUnlocker.asi'],mfgAsi:{host:'dbghelp.dll',supplement:false},
    notes:'[**记得开启抗锯齿**](#fg-blue)',presets:{...standalone.presets,values,defaults:{...values,rtx_asi_overlap:'auto'}}};
  const list='/v1/recipes?game='+draft.game.id;
  assert.equal((await get('/v1/capabilities',next)).mfg182,1);
  assert.throws(()=>recipe({...v181,presets:standalone.presets}));
  assert.throws(()=>recipe({...draft,presets:standalone.presets}));
  assert.throws(()=>recipe({...draft,mfgAsi:{...draft.mfgAsi,supplement:true}}));
  for(const invalid of [{rtx_dlss_low:'90'}, {rtx_dlss_high:'49'}, {rtx_asi_overlap_max:'9'}, {rtx_asi_overlap:'unsafe'}])
    assert.throws(()=>recipe({...draft,presets:{...draft.presets,values:{...values,...invalid}}}));
  for(const c of [draft,standalone]) await assert.rejects(post(c,old),/client_update_required/);
  await post(v181,old);
  const card=await post(draft,next), route='/v1/recipes/'+card.id;
  const plain=await post(standalone,next);
  for(const id of [plain.id,card.id]) await assert.rejects(get('/v1/recipes/'+id,old),/client_update_required/);
  for(const [h,count] of [[next,3],[old,1],[next,3],[{},1]]){
    assert.equal((await get('/v1/games?q='+draft.game.id,h)).items[0].recipes,count);
    for(const suffix of ['','&mine=1','&sort=updated','&sort=downloads']) {
      const page=await get(list+suffix,h);
      assert.equal(page.total,count);
      assert.equal(page.items.length,count);
    }
  }
  const received=(await get(route,next)).content;
  assert.deepEqual(received.presets,draft.presets);
  assert.equal(received.notes,draft.notes);
  await f.call('PUT',route,{revision:1,content:v181},user.token,'ip',16,next);
  assert.equal((await get(list,old)).total,2);
  await f.call('PUT',route,{revision:2,content:draft},user.token,'ip',16,next);
  assert.equal((await get(list,old)).total,1);
});

test('MFG ASI shares use a fixed host list, portable rendering settings and per-client pages',async t=>{
  const f=fixture(t), user=await f.login();
  const old={'x-rtxfg-renodx':'1','x-rtxfg-renodx-21':'1','x-rtxfg-yanyun-nr':'1',accept:'application/vnd.rtxfg.mfg180+json'};
  const next={...old, accept:old.accept+', application/vnd.rtxfg.mfg-asi-v1+json'};
  const normal={...content(),scheme:'rtx40mfg-1.3.3-hf2',patchVersion:'1.8.1',entries:['OptiScaler/plugins/MFGUnlocker.asi']};
  const draft={...normal, mfgAsi:{host:'dbghelp.dll',supplement:true},
    presets:{schema:1,profile:'rtxmfg_universal_133',
      values:{rtx_asi_output:'XeFG',rtx_asi_xefg:'3',rtx_asi_enabled:'true',rtx_asi_scene_mode:'balanced'},
      defaults:{rtx_asi_output:'auto',rtx_asi_xefg:'auto',rtx_asi_enabled:'auto',rtx_asi_scene_mode:'auto'}}};
  const get=(url,h)=>f.call('GET',url,null,user.token,'ip',16,h);
  const post=(body,h)=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:body},user.token,'ip',16,h);
  assert.equal((await get('/v1/capabilities',next)).mfgAsi,1);
  for(const changes of [{entries:['version.dll']},{mfgAsi:undefined},{patchVersion:'1.7.3'},
    {mfgAsi:{host:'other.dll',supplement:false}},{mfgAsi:{host:'dbghelp.dll',supplement:1}},
    {mfgAsi:{...draft.mfgAsi,extra:'ignored'}},{patchVersion:'1.8.2'}]) {
    assert.throws(()=>recipe({...draft,...changes}));
  }
  for(const [k,v] of [['rtx_asi_language','en'],['rtx_asi_plugins','false'],['rtx_asi_output','custom'],
    ['rtx_asi_xefg','7'],['rtx_asi_input','MFGUnlocker'],['rtx_asi_path','x']]) {
    assert.throws(()=>recipe({...draft,presets:{...draft.presets,values:{[k]:v},defaults:{[k]:v}}}));
  }
  for(const [key, minimum] of [['rtx_asi_xe_target','10'], ['rtx_asi_dlss_target','0'], ['rtx_asi_fps_limit','0']]) {
    const withFps = value => recipe({...draft,presets:{...draft.presets,values:{[key]:value},defaults:{[key]:'auto'}}});
    for (const value of ['auto',minimum,'143.5','239.999999','1000']) {
      assert.equal(withFps(value).presets.values[key],value);
    }
    for (const value of ['.5','1e2','00','nan','1000.000001','-1','144.0000001',...(minimum==='10'?['9.999999']:[])]) {
      assert.throws(()=>withFps(value));
    }
  }
  const host173={...draft,patchVersion:'1.7.3',mfgAsi:{...draft.mfgAsi,supplement:false},
    presets:{...draft.presets,values:{rtx_asi_provider:'None'},defaults:{rtx_asi_provider:'auto'}}};
  assert.deepEqual(recipe(host173).mfgAsi,host173.mfgAsi);
  assert.throws(()=>recipe({...host173,presets:{...host173.presets,values:{rtx_asi_provider:'MFGUnlocker'}}}));
  await assert.rejects(post(draft,old),/client_update_required/);
  await post(normal,old);
  const card=await post(draft,next), route='/v1/recipes/'+card.id, list='/v1/recipes?game='+draft.game.id;
  await assert.rejects(get(route,old),/client_update_required/);
  for(const [h,n] of [[next,2],[old,1],[{},1],[next,2]]) {
    assert.equal((await get('/v1/games?q='+draft.game.id,h)).items[0].recipes,n);
    for(const suffix of ['','&mine=1','&sort=updated','&sort=downloads']) {
      const page=await get(list+suffix,h);
      assert.equal(page.total,n);
      assert.equal(page.items.length,n);
      if(n===2) assert.deepEqual(page.items.find(row=>row.id===card.id).content.mfgAsi,draft.mfgAsi);
    }
  }
  const current=(await get(route,next)).content;
  assert.deepEqual(current.presets,draft.presets);
  await f.call('PUT',route,{revision:1,content:{...current,title:'4X'}},user.token,'ip',16,next);
  assert.deepEqual((await get(route,next)).content.mfgAsi,draft.mfgAsi);
  assert.equal((await get(list,old)).total,1);
  await f.call('PUT',route,{revision:2,content:normal},user.token,'ip',16,next);
  assert.equal((await get(list,old)).total,2);
});

test('RenoDX 2.1: x86 and standalone cards stay isolated across client generations, caches and edits',async t=>{
  const f=fixture(t),user=await f.login();
  const old={'x-rtxfg-renodx':'1','x-rtxfg-yanyun-nr':'1'};
  const next={...old,'x-rtxfg-renodx-21':'1'};
  const previous={...content(),scheme:'mfg-unlock-renodx',patchVersion:'2.0.0'};
  const current={...previous,patchVersion:'2.1.1',presets:{schema:1,profile:'mfg_unlock_ini',
    values:{ada_jitter:'0',ada_scene_force:'1',ada_scene_fg:'0',ada_add_fg:'1',ada_sr:'1'},
    defaults:{ada_jitter:'1',ada_scene_force:'0',ada_scene_fg:'1',ada_add_fg:'0',ada_sr:'0'}}};
  const x86={...current,scheme:'mfg-unlock-renodx-x86',renderer:'dx11',entries:['d3d11.dll'],
    presets:{schema:1,profile:'mfg_unlock32_ini',values:{ada_add_fg:'1',ada_sr_mode:'dlaa',ada_force:'4'},
      defaults:{ada_add_fg:'1',ada_sr_mode:'dlaa',ada_force:'0'}}};
  const post=(body,h=next)=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:body},user.token,'ip',16,h);
  const get=(route,h)=>f.call('GET',route,null,user.token,'ip',16,h);
  assert.equal((await get('/v1/capabilities',next)).renoDx21,1);
  assert.throws(()=>recipe({...current,patchVersion:'2.0.0'}),/unsupported_preset_version/);
  for(const entries of [['dxgi.dll'],['d3d11.dll','d3d9.dll'],['version.dll']])
    assert.throws(()=>recipe({...x86,entries}),/invalid_entries/);
  assert.deepEqual(recipe({...x86,entries:['d3d9.dll']}).entries,['d3d9.dll']);
  for(const fields of [{patchVersion:'2.0.0'},{neuralRuntime:'310.9.16'},{runtimes:complete().runtimes},
    {presets:current.presets},{presets:{...x86.presets,values:{...x86.presets.values,ada_add_fg:'0'}}}])
    assert.throws(()=>recipe({...x86,...fields}));
  await assert.rejects(post(current,old),/client_update_required/);
  await assert.rejects(post(x86,old),/client_update_required/);
  const all=[];
  for(const c of [content(),previous,current,x86])all.push(await post(c));
  const list='/v1/recipes?game='+previous.game.id;
  for(const [h,n] of [[next,4],[old,2],[{},1],[{'x-rtxfg-renodx-21':'1'},1],[next,4],[old,2]]) {
    const ids=all.slice(0,n).map(c=>c.id).sort();
    const matches=await get('/v1/games?q='+previous.game.id,h);
    assert.equal(matches.items[0].recipes,n);
    for(const suffix of ['','&mine=1','&sort=updated','&sort=downloads']){
      const result=await get(list+suffix,h);
      assert.equal(result.total,n);
      assert.deepEqual(result.items.map(c=>c.id).sort(),ids);
      assert.equal(result.nextOffset,null);
    }
  }
  for(const c of all.slice(2)) {
    await assert.rejects(get('/v1/recipes/'+c.id,old),/client_update_required/);
    assert.deepEqual((await get('/v1/recipes/'+c.id,next)).content.presets,c.content.presets);
  }
  const legacy=await f.call('GET','/v1/games?q='+encodeURIComponent(previous.game.name),null,user.token,'ip',2);
  assert.equal(legacy.items[0].recipes,1);
  f.db.prepare('UPDATE recipes SET content=? WHERE id=?').run(JSON.stringify(previous),all[2].id);
  assert.equal((await get(list,old)).total,3);
  f.db.prepare("UPDATE recipes SET status='hidden' WHERE id=?").run(all[3].id);
  assert.equal((await get(list,next)).total,3);
  assert.equal((await get(list,old)).total,3);
  assert.equal((await get(list,{})).total,1);
});

test('RenoDX pagination filters by client before counting, sorting and slicing the feed',async t=>{
  const f=fixture(t);
  const old={'x-rtxfg-renodx':'1','x-rtxfg-yanyun-nr':'1'};
  const current={...old,'x-rtxfg-renodx-21':'1'};
  const plain=content();
  const v2={...plain,scheme:'mfg-unlock-renodx',patchVersion:'2.0.0'};
  const v21={...v2,patchVersion:'2.1.1'};
  const helper={...v21,scheme:'mfg-unlock-renodx-x86',renderer:'dx11',entries:['d3d11.dll']};
  const items=[plain,v2,v21,helper].map(body=>JSON.stringify(recipe(body)));
  f.db.prepare('INSERT INTO users VALUES(?,?,0,0)').run('author','author@example.invalid');
  const add=f.db.prepare('INSERT INTO recipes(id,author,game,content,updated,submission,created) VALUES(?,?,?,?,?,?,?)');
  const ids=[];
  for(let i=0;i<109;i++){
    const id=randomUUID(),time=1800000000-i;
    add.run(id,'author',plain.game.id,items[i%4],time,randomUUID(),time);
    ids.push(id);
  }
  // Interleave headers to exercise a warm cache as well as the indexed paths.
  for(const [headers,visible] of [[current,4],[old,2],[{},1],[old,2],[current,4]]){
    const expected=ids.filter((_,i)=>i%4<visible);
    const seen=[];
    for(let offset=0;offset!==null;){
      const route='/v1/recipes?game='+plain.game.id+'&sort=updated&offset='+offset;
      const page=await f.call('GET',route,null,null,'ip',16,headers);
      assert.equal(page.total,expected.length);
      assert.deepEqual(page.items.map(item=>item.id),expected.slice(offset,offset+24));
      seen.push(...page.items.map(item=>item.id));
      assert.equal(page.nextOffset,seen.length===expected.length?null:offset+24);
      offset=page.nextOffset;
    }
    assert.deepEqual(seen,expected);
  }
});

test('RenoDX: independent profiles, private SL, paired XeSS and old-client pagination',async t=>{
  const f=fixture(t), u=await f.login();
  const modern={'x-rtxfg-renodx':'1','x-rtxfg-native-streamline':'1','x-rtxfg-yanyun-nr':'1'};
  const c={...content(),scheme:'mfg-unlock-renodx',patchVersion:'2.0.0',entries:['dxgi.dll'],
    presets:{schema:1,profile:'mfg_unlock_ini',values:{ada_method:'Xmx',ada_force:'4',ada_add_fg:'1'},
      defaults:{ada_method:'DLSSG',ada_force:'0',ada_add_fg:'0'}},
    runtimes:{schema:1,components:[
      {kind:'renodx-sl',source:'managed',packageVersion:'2.14.16',versions:['2.14.16']},
      {kind:'xell',source:'managed',packageVersion:'3.0.2',versions:['1.3.2.10']},
      {kind:'xess_fg',source:'managed',packageVersion:'3.0.2',versions:['1.3.1.78']},
    ]}};
  const post=body=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:body},u.token,'test-ip',16,modern);
  assert.equal((await f.call('GET','/v1/capabilities')).renoDx,1);
  await assert.rejects(f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',16),/client_update_required/);
  const first=await post(c);
  assert.deepEqual(first.content.presets,c.presets);
  assert.deepEqual(first.content.runtimes,c.runtimes);
  const old=await post(content());
  for (const headers of [modern,{},modern]) {
    const result=await f.call('GET','/v1/games?q='+c.game.id,null,u.token,'test-ip',16,headers);
    assert.equal(result.items[0].recipes,headers===modern?2:1);
  }
  const legacy=await f.call('GET','/v1/games?q='+encodeURIComponent(c.game.name),null,u.token,'test-ip',2);
  assert.equal(legacy.items[0].recipes,1);
  for(const mine of [false,true]){
    for(const headers of [modern,{},modern]){
      const page=await f.call('GET','/v1/recipes?game=steam:292030'+(mine?'&mine=1':''),null,u.token,'test-ip',16,headers);
      assert.equal(page.total,headers===modern?2:1);
      assert.equal(page.items.length,page.total);
      assert.ok(page.items.some(r=>r.id===old.id));
      assert.equal(page.items.some(r=>r.id===first.id),headers===modern);
    }
  }
  await assert.rejects(f.call('GET','/v1/recipes/'+first.id,null,u.token,'test-ip',16),/client_update_required/);
  for(const name of ['version.dll','dxgi.dll','winmm.dll','dinput8.dll','d3d12.dll','d3d11.dll']) assert.deepEqual(recipe({...c,entries:[name]}).entries,[name]);
  for(const bad of [{entries:['winmm.dll','version.dll']},{entries:['winhttp.dll']},{patchVersion:'1.8.1'},
    {presets:{...c.presets,profile:'rtxmfg_universal_133'}},{runtimes:{schema:1,components:c.runtimes.components.slice(0,2)}}]){
    assert.throws(()=>recipe({...c,...bad}));
  }
  assert.throws(()=>recipe({...content(),runtimes:c.runtimes}));
  for(const key of ['ada_language','ada_overlay']) {
    const draft=structuredClone(c);
    draft.presets.values[key]='1';
    draft.presets.defaults[key]='0';
    assert.throws(()=>recipe(draft));
  }
});

test('standalone OptiScaler presets survive an older client editing the notes', async t => {
  const f = fixture(t), user = await f.login();
  const headers = {'x-rtxfg-optiscaler-nr':'1','x-rtxfg-optiscaler-sl':'1'};
  const presets = {schema:1, profile:'optiscaler_nr_ini', values:{nr_passes:'2'}, defaults:{nr_passes:'auto'}};
  const runtimes = {schema:1,components:[{kind:'optiscaler-sl',source:'managed',versions:['2.14.16'],packageVersion:'2.14.16'}]};
  const setup = {...content(), scheme:'optiscaler-nr-presr-mfg', patchVersion:'0.9.97', entries:['OptiScaler.asi'], presets, runtimes};
  const posted = await f.call('POST','/v1/recipes',{submission:randomUUID(),content:setup},user.token,'test-ip',16,headers);
  const path = '/v1/recipes/'+posted.id;
  const old = await f.call('GET',path,null,user.token,'test-ip',16);
  assert.equal(old.content.presets,undefined);
  assert.equal(old.content.runtimes,undefined);
  await f.call('PUT',path,{revision:1,content:{...old.content,notes:'Updated notes'}},user.token,'test-ip',16);
  const fresh = await f.call('GET',path,null,user.token,'test-ip',16,headers);
  assert.deepEqual(fresh.content.presets,presets);
  assert.deepEqual(fresh.content.runtimes,runtimes);
  assert.throws(()=>recipe({...content(),runtimes}));
  assert.deepEqual(fresh.content.entries,['OptiScaler.asi']);
  assert.throws(()=>recipe({...setup,entries:['dxgi.dll','version.dll']}));
});

test('an empty Encore inventory survives listing and edits, legacy omissions stay omitted',async t=>{
  const f=fixture(t), user=await f.login(), headers={'x-rtxfg-encore270':'1'};
  const runtimes={schema:1,components:[]};
  for(const explicit of [true,false]){
    const draft={...content(),patchVersion:'2.7.0',title:explicit?'No runtime':'Old card',...(explicit?{runtimes}:{})};
    const post=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:draft},user.token,'ip',16,headers);
    const expected=explicit?runtimes:undefined;
    assert.deepEqual(post.content.runtimes,expected);
    const route='/v1/recipes/'+post.id;
    const read=await f.call('GET',route,null,user.token,'ip',16,headers);
    assert.deepEqual(read.content.runtimes,expected);
    const edited={...read.content,notes:'Updated notes'};
    delete edited.runtimes;
    await f.call('PUT',route,{revision:1,content:edited},user.token,'ip',16,headers);
    const after=await f.call('GET',route,null,user.token,'ip',16,headers);
    assert.deepEqual(after.content.runtimes,expected);
  }
});

test('4.3.60 extension and MFG settings survive edits made with 4.3.59',async t=>{
  const f=fixture(t),user=await f.login();
  const old={'x-rtxfg-optiscaler-nr':'1','x-rtxfg-optiscaler-01010':'1','x-rtxfg-optiscaler-sl':'1',
    accept:'application/json, application/vnd.rtxfg.opti-accel-v1+json, application/vnd.rtxfg.opti01016+json'};
  const modern={...old,accept:old.accept+', application/vnd.rtxfg.opti01017+json, application/vnd.rtxfg.mfg180+json'};
  const ext={kind:'optiscaler-srrr',source:'managed',versions:['0.10.17'],packageVersion:'0.10.17'};
  const opti={...content(),scheme:'optiscaler-nr-presr-mfg',patchVersion:'0.10.17',entries:['dxgi.dll'],
    runtimes:{schema:1,components:[ext]}};
  const mfg={...content(),scheme:'rtx40mfg-1.3.3-hf2',patchVersion:'1.8.0',entries:['version.dll'],
    presets:{schema:1,profile:'rtxmfg_universal_133',values:{rtx_dynamic_max:'4',rtx_xemfg_block_hudless:'1'},
      defaults:{rtx_dynamic_max:'0',rtx_xemfg_block_hudless:'0'}}};
  for(const draft of [opti,mfg]) {
    const post=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:draft},user.token,'ip',16,modern);
    const route='/v1/recipes/'+post.id;
    const read=async headers=>(await f.call('GET',route,null,user.token,'ip',16,headers)).content;
    const previous=await read(old);
    assert.equal(previous.presets,undefined);
    assert.equal(previous.runtimes,undefined);
    await f.call('PUT',route,{revision:1,content:{...previous,title:'Edit from previous client'}},user.token,'ip',16,old);
    const revised=await read(modern);
    assert.deepEqual(revised.presets,draft.presets);
    assert.deepEqual(revised.runtimes,draft.runtimes);
  }
  assert.throws(()=>recipe({...mfg,patchVersion:'1.7.3'}));
  assert.throws(()=>recipe({...mfg,entries:['version.dll','dxgi.dll']}));
  assert.throws(()=>recipe({...opti,patchVersion:'0.10.16'}));
  assert.doesNotThrow(()=>recipe({...mfg,presets:undefined,entries:['OptiScaler/plugins/MFGUnlocker.asi']}));
  const plugin={...mfg,patchVersion:'1.8.1',renderer:'vulkan',entries:['OptiScaler/plugins/MFGUnlocker.asi']};
  const saved=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:plugin},user.token,'ip',16,modern);
  const read=await f.call('GET','/v1/recipes/'+saved.id,null,user.token,'ip',16,modern);
  assert.equal(read.content.patchVersion,'1.8.1');
  assert.deepEqual(read.content.entries,plugin.entries);
  assert.deepEqual(read.content.presets,plugin.presets);
  assert.throws(()=>recipe({...plugin,entries:['version.dll','winmm.dll']}));
});
test('0.10.16 pass settings and Pipo sm86-11 round-trip through older card editors',async t=>{
  const f=fixture(t), user=await f.login();
  const old={'x-rtxfg-pipo042':'1','x-rtxfg-optiscaler-nr':'1','x-rtxfg-optiscaler-01010':'1',
    'x-rtxfg-optiscaler-sl':'1','x-rtxfg-native-streamline':'1',
    accept:'application/json, application/vnd.rtxfg.opti-accel-v1+json'};
  const modern={...old,accept:old.accept+', application/vnd.rtxfg.pipo045+json, application/vnd.rtxfg.opti01016+json'};
  const ext={kind:'optiscaler-srrr',source:'managed',versions:['0.10.16'],packageVersion:'0.10.16'};
  const opti={...content(),scheme:'optiscaler-nr-presr-mfg',patchVersion:'0.10.16',entries:['dxgi.dll'],
    presets:{schema:1,profile:'optiscaler_nr_ini',
      values:{nr_passes:'3',nr_pass2_borrow_below:'true',nr_pass2_borrow_level:'16',nr_pass3_scale:'auto'},
      defaults:{nr_passes:'auto',nr_pass2_borrow_below:'auto',nr_pass2_borrow_level:'auto',nr_pass3_scale:'auto'}},
    runtimes:{schema:1,components:[ext]}};
  const pipo={...content(),scheme:'pipo-sm86-10',patchVersion:'0.4.5-pipo',entries:['version.dll'],
    presets:{schema:1,profile:'upstream043',values:{rr_mode:'Mixed',xefg_mode:'Performance'},defaults:{rr_mode:'Off',xefg_mode:'Quality'}}};
  for(const draft of [opti,pipo]){
    const post=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:draft},user.token,'ip',16,modern);
    const route='/v1/recipes/'+post.id;
    const read=async headers=>(await f.call('GET',route,null,user.token,'ip',16,headers)).content;
    const previous=await read(old);
    assert.equal(previous.presets,undefined);
    assert.equal(previous.runtimes,undefined);
    await f.call('PUT',route,{revision:1,content:{...previous,title:'Edited on 4.3.58'}},user.token,'ip',16,old);
    const current=await read(modern);
    assert.deepEqual(current.presets,draft.presets);
    assert.deepEqual(current.runtimes,draft.runtimes);
  }
  assert.throws(()=>recipe({...opti,patchVersion:'0.10.11',runtimes:undefined}));
  assert.throws(()=>recipe({...opti,patchVersion:'0.10.11',presets:undefined}));
  assert.throws(()=>recipe({...pipo,patchVersion:'0.4.2-pipo'}));
  assert.throws(()=>recipe({...pipo,entries:['version.dll','dxgi.dll']}), /invalid_entries/);
  for (const entry of ['version.dll','winmm.dll','dbghelp.dll','dinput8.dll','dxgi.dll','d3d12.dll']) {
    assert.deepEqual(recipe({...pipo,entries:[entry]}).entries,[entry]);
  }
  assert.throws(()=>recipe({...opti,presets:{...opti.presets,values:{...opti.presets.values,nr_pass2_borrow_level:'3'}}}));
});
test('private OptiScaler 0.10.11 extension is optional and old editors leave it intact',async t=>{
  const f=fixture(t), user=await f.login();
  const old={'x-rtxfg-optiscaler-sl':'1'};
  const modern={...old,accept:'application/json, application/vnd.rtxfg.opti-accel-v1+json'};
  const component=(kind,v)=>({kind,source:'managed',versions:[v],packageVersion:v});
  const base=component('optiscaler-sl','2.14.16'), addon=component('optiscaler-srrr','0.10.11');
  const setup={...content(),scheme:'optiscaler-nr-presr-mfg',patchVersion:'0.10.11',
    runtimes:{schema:1,components:[base,addon]}};
  const post=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:setup},user.token,'ip',16,modern);
  const route='/v1/recipes/'+post.id;
  const read=async h=>(await f.call('GET',route,null,user.token,'ip',16,h)).content;
  const previous=await read(old);
  assert.deepEqual(previous.runtimes.components,[base]);
  await f.call('PUT',route,{revision:1,content:{...previous,title:'Updated'}},user.token,'ip',16,old);
  assert.deepEqual((await read(modern)).runtimes,setup.runtimes);
  await f.call('PUT',route,{revision:2,content:previous},user.token,'ip',16,modern);
  assert.deepEqual((await read(modern)).runtimes.components,[base]);
  assert.throws(()=>recipe({...setup,patchVersion:'0.10.10'}));
  assert.throws(()=>recipe({...setup,scheme:content().scheme}));
  assert.throws(()=>recipe({...setup,runtimes:{schema:1,components:[{...addon,source:'game'}]}}));
});

test('cloud icons round trip anonymously, stay out of feeds and respect author, status, revision and legacy edits',async t=>{
  const f=fixture(t);
  const user=await f.login(), other=await f.login('other@example.com');
  const modern={accept:'application/vnd.rtxfg.game-icons-v1+json'};
  const request=(method,path,body,token=user.token)=>f.call(method,path,body,token,'ip',false,modern);
  const icon=Buffer.alloc(16384,225).toString('base64');
  const b={content:content(),submission:randomUUID(),icon};
  assert.equal((await f.call('GET','/v1/capabilities')).gameIcons,1);
  const a=await request('POST','/v1/recipes',b);
  assert.equal(a.ownGameIcon,true);
  assert.ok(!JSON.stringify(a).includes(icon));
  assert.equal((await request('POST','/v1/recipes',b)).id,a.id);
  const route='/v1/recipes/'+a.id;
  const list=()=>f.call('GET','/v1/discover');
  const read=key=>f.call('GET','/v1/discover/icons?ids='+key).then(result=>result.icons);
  const hash=(await list()).items[0].icon;
  assert.match(hash,/^[a-f0-9]{64}$/);
  assert.deepEqual(await read(hash),{[hash]:icon});
  assert.equal((await request('GET',route,null,other.token)).ownGameIcon,undefined);
  assert.equal((await f.call('GET',route,null,user.token)).ownGameIcon,undefined);
  await reject(request('PUT',route,{content:content(),revision:1,icon:null},other.token),'not_owner');
  await f.call('PUT',route,{content:content(),revision:1},user.token); // old client
  assert.equal((await list()).items[0].icon,hash);
  await reject(request('PUT',route,{content:content(),revision:1,icon:null}),'revision_changed');
  assert.deepEqual(await read(hash),{[hash]:icon});
  f.db.prepare("UPDATE recipes SET status='hidden' WHERE id=?").run(a.id);
  assert.deepEqual(await read(hash),{});
  f.db.prepare("UPDATE recipes SET status='visible' WHERE id=?").run(a.id);
  f.db.prepare('UPDATE users SET blocked=1 WHERE id=?').run(a.author);
  assert.deepEqual(await read(hash),{});
  f.db.prepare('UPDATE users SET blocked=0 WHERE id=?').run(a.author);
  assert.equal((await list()).items[0].icon,hash);
  await request('PUT',route,{content:content(),revision:2,icon:null});
  assert.deepEqual(await read(hash),{});
  assert.equal((await list()).items[0].icon,undefined);
  await request('PUT',route,{content:content(),revision:3,icon});
  await request('DELETE',route,{revision:4});
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM recipe_icons').get().n,0);
  assert.deepEqual(await read(hash),{});
});
test('cloud icons reject malformed input atomically, remove hidden RGB and never accept a URL',async t=>{
  const f=fixture(t), user=await f.login();
  const publish=icon=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:content(),icon},user.token);
  const raw=Buffer.alloc(16384,180);
  for(const bad of ['file:///C:/Users/any','https://invalid',{},0,'!',raw.subarray(1).toString('base64'),
    Buffer.alloc(16384).toString('base64'),Buffer.alloc(16385).toString('base64'),'='.repeat(21848)]) {
    await reject(publish(bad),'invalid_game_icon');
  }
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM recipes').get().n,0);
  raw[3]=0;
  await publish(raw.toString('base64'));
  const read=query=>f.call('GET','/v1/discover/icons?ids='+query);
  const key=(await f.call('GET','/v1/discover')).items[0].icon;
  raw.fill(0,0,3);
  assert.equal((await read(key)).icons[key],raw.toString('base64'));
  for (const bad of ['','..%2Fetc','https://invalid',key+','+key,Array(13).fill(key).join(',')]) {
    await reject(read(bad),'invalid_game_icon');
  }
});
test('the cloud icon follows a reviewed game group and counts unique authors, not repeated submissions',async t=>{
  const f=fixture(t,{games:[{id:'Q123',keys:['steam:292030','gog:141'],zh:'巫师 3',en:'The Witcher 3'}]});
  const a=await f.login(), b=await f.login('second@example.com'), c=await f.login('third@example.com');
  const share=(u,id,value)=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:{...content(),game:{id,name:'Witcher'}},icon:Buffer.alloc(16384,value).toString('base64')},u.token);
  const icon=async()=> (await f.call('GET','/v1/discover?game=gog:141')).items[0].icon;
  await share(a,'steam:292030',191);
  const first=await icon();
  f.tick(1);
  await share(b,'gog:141',178);
  await share(b,'gog:141',178);
  assert.equal(await icon(),first);
  const latest=await share(c,'steam:292030',178);
  assert.notEqual(await icon(),first);
  await f.call('DELETE','/v1/recipes/'+latest.id,{revision:1},c.token);
  assert.equal(await icon(),first);
});
test('discover aggregates only public activity, merges reviewed aliases and refreshes after edits',async t=>{
  const f=fixture(t,{games:[{id:'Q123',keys:['steam:292030','gog:141'],zh:'巫师 3',en:'The Witcher 3'}]});
  const alice=await f.login(),bob=await f.login('bob@example.com');
  const publish=async (author,id,name)=>f.call('POST','/v1/recipes',{submission:randomUUID(),
    content:{...content(),game:{id,name},title:name,notes:'PrivateNoteTest'}},author.token);
  const a=await publish(alice,'steam:292030','Witcher');
  const b=await publish(bob,'gog:141','Witcher GOG');
  const c=await publish(alice,'steam:1234','Demo');
  await f.call('PUT','/v1/me/profile',{nickname:'River'},alice.token);
  await f.call('PUT','/v1/me/avatar',{avatar:99},alice.token);
  const read=(parameters='')=>f.call('GET','/v1/discover'+parameters);
  const install=async (id,operation=randomUUID())=>f.call('POST','/v1/recipes/'+id+'/installs',{operation});
  const op=randomUUID();
  assert.equal((await read()).totals.downloads,0);
  await install(b.id,op); await install(b.id,op);
  await install(c.id); await install(c.id);
  f.db.prepare('INSERT INTO likes VALUES(?,1,?)').run(a.id,b.author);
  const all=await read();
  assert.deepEqual(all.totals,{games:2,players:2,recipes:3,likes:1,downloads:3});
  assert.deepEqual(all.items.map(g=>g.name),['Demo','巫师 3']);
  assert.equal((await read('?q=witcher')).items[0].rank,2);
  assert.equal((await read('?q=巫师')).items[0].rank,2);
  assert.equal(all.players[0].name,'River'); assert.equal(all.players[0].avatar,99);
  assert.equal(all.players[0].games,2);
  assert.equal(all.schemes[0].recipes,3);
  assert.deepEqual(all.graphics,[{id:'RTX 30',recipes:3,downloads:3,likes:1}]);
  const detail=await read('?game=gog:141');
  assert.equal(detail.game,'steam:292030');
  assert.deepEqual(detail.items[0].keys,['gog:141','steam:292030']);
  assert.equal(detail.players[0].downloads,1);
  assert.equal(detail.picks[0].title,'Witcher GOG');
  assert.ok(!JSON.stringify(detail).includes('PrivateNoteTest'));
  for(const secret of [alice.token,bob.token,a.author,b.author,'@example.com','email','links','cpuModel']){
    assert.ok(!JSON.stringify(all).includes(secret));
  }
  f.db.prepare("UPDATE recipes SET status='hidden' WHERE id=?").run(c.id);
  assert.equal((await read()).items.length,1);
  f.db.prepare('UPDATE users SET blocked=1 WHERE id=?').run(b.author);
  assert.deepEqual((await read()).totals,{games:1,players:1,recipes:1,likes:0,downloads:0});
  await reject(read('?game=../fake'),'invalid_game');
  await reject(read('?offset=-1'),'invalid_offset');
  await reject(read('?game=gog:141&offset=1'),'invalid_offset');
  await reject(read('?game=gog:141&q=witcher'),'invalid_query');
  await f.call('DELETE','/v1/recipes/'+a.id,{revision:1},alice.token);
  assert.deepEqual((await read()).items,[]);
});

test('OptiScaler 0.10.10 parameters survive an edit from an earlier OptiScaler client', async t => {
  const f=fixture(t), u=await f.login();
  const legacy={'x-rtxfg-optiscaler-nr':'1'}, modern={...legacy,'x-rtxfg-optiscaler-01010':'1'};
  const presets={schema:1, profile:'optiscaler_nr_ini',values:{xe_dynamic:'true',nr_reapply_2:'false'},defaults:{xe_dynamic:'auto',nr_reapply_2:'auto'}};
  const draft={...content(),scheme:'optiscaler-nr-presr-mfg',patchVersion:'0.10.10',entries:['dxgi.dll'],presets};
  assert.throws(()=>recipe({...draft,patchVersion:'0.10.0'}));
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:draft},u.token,'test-ip',16,modern);
  const path='/v1/recipes/'+posted.id;
  const prior=await f.call('GET',path,null,u.token,'test-ip',16,legacy);
  assert.equal(prior.content.presets,undefined);
  await f.call('PUT',path,{revision:1,content:{...prior.content,notes:'仅改备注'}},u.token,'test-ip',16,legacy);
  assert.deepEqual((await f.call('GET',path,null,u.token,'test-ip',16,modern)).content.presets,presets);
});

test('creator homepages and the 1.7.2 route survive a legacy edit; the author can remove them', async t => {
  const f = fixture(t), user = await f.login();
  const modern = {'x-rtxfg-mfg172':'1', 'x-rtxfg-creator-links':'1'};
  const presets = {schema:1, profile:'rtxmfg_universal_133', values:{rtx_xemfg_route:'2'}, defaults:{rtx_xemfg_route:'auto'}};
  const setup = {...content(), scheme:'rtx40mfg-1.3.3-hf2', patchVersion:'1.7.2', entries:['version.dll'], presets,
    links:{bilibili:'https://space.bilibili.com/42?from=share', tutorial:'https://www.bilibili.com/video/BV123'}};
  const posted = await f.call('POST','/v1/recipes',{submission:randomUUID(),content:setup},user.token,'test-ip',16,modern);
  assert.equal(posted.content.links.bilibili,'https://space.bilibili.com/42');
  assert.deepEqual(posted.content.presets,presets);
  const path = '/v1/recipes/'+posted.id;
  const old = await f.call('GET',path,null,user.token,'test-ip',16);
  assert.equal(old.content.presets,undefined);
  assert.equal(old.content.links,undefined);
  await f.call('PUT',path,{revision:1,content:{...old.content, notes:'Changed on older client'}},user.token,'test-ip',16);
  const fresh = await f.call('GET',path,null,user.token,'test-ip',16,modern);
  assert.deepEqual(fresh.content.links,posted.content.links);
  assert.deepEqual(fresh.content.presets,presets);
  const {links, presets:removed, ...without} = fresh.content;
  const updated = await f.call('PUT',path,{revision:2,content:without},user.token,'test-ip',16,modern);
  assert.equal(updated.content.links,undefined);
  assert.equal(updated.content.presets,undefined);
  assert.throws(()=>recipe({...setup,patchVersion:'1.7.1'}));
  for (const links of [{bilibili:'https://space.bilibili.com.evil.com/1'},{tutorial:'file:///c:/secret'}, {tutorial:'https:video.example.com'}, {tutorial:'https://127.0.0.1/'}]) {
    assert.throws(()=>recipe({...setup,links}));
  }
});

test('optional display name survives old clients and can be edited and cleared', async t => {
  const f = fixture(t), user = await f.login(), modern = {'x-rtxfg-author-name':'1'};
  assert.equal((await f.call('GET','/v1/capabilities')).authorName,1);
  const created = await f.call('POST','/v1/recipes',{submission:randomUUID(),content:{...content(),authorName:' 星野🌙 '}},user.token,'ip',16,modern);
  const path = '/v1/recipes/'+created.id;
  const read = headers => f.call('GET',path,null,undefined,'guest',16,headers);
  const edit = (revision, data, headers) => f.call('PUT',path,{revision,content:data},user.token,'ip',16,headers);
  assert.equal((await read(modern)).content.authorName,'星野🌙');
  const legacy = (await read({})).content;
  assert.equal(legacy.authorName,undefined);
  await edit(created.revision,{...legacy,notes:'new notes'},{});
  const kept = await read(modern);
  assert.equal(kept.content.authorName,'星野🌙');
  const renamed = await edit(kept.revision,{...kept.content,authorName:'Luna'},modern);
  assert.equal(renamed.content.authorName,'Luna');
  await edit(renamed.revision,{...renamed.content,authorName:''},modern);
  assert.equal((await read(modern)).content.authorName,undefined);
  for (const bad of ['A\nB','A\u2028B','x'.repeat(33),'<script>']) assert.throws(()=>recipe({...content(),authorName:bad}));
});

test('player avatars belong to an account, update old cards and cannot leak to legacy readers', async t => {
  const f=fixture(t), author=await f.login(), other=await f.login('other@example.com');
  const v2={accept:'application/json, application/vnd.rtxfg.cards-v2+json'};
  const me=(token,avatar)=>f.call(avatar===undefined?'GET':'PUT','/v1/me/avatar',
    avatar===undefined?null:{avatar},token,'local',16,v2);
  const list=(token,headers=v2)=>f.call('GET','/v1/recipes?game=steam:292030',null,token,'here',16,headers);
  assert.equal((await f.call('GET','/v1/capabilities')).playerCards,2);
  const card=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},author.token,'local',16);
  await reject(me(undefined,2),'login_required');
  for(const invalid of [-1,149,1.1,'2',null,'<svg/>']) await reject(me(author.token,invalid),'invalid_avatar');
  await reject(f.call('PUT','/v1/me/avatar',{avatar:1,user:other.user.id},author.token),'unsupported_field');
  assert.equal((await me(author.token,12)).avatar,12);
  assert.equal((await me(author.token,48)).avatar,48);
  assert.equal((await me(author.token,148)).avatar,148);
  assert.equal((await me(author.token)).avatar,148);
  assert.equal((await me(other.token)).avatar,0);
  const page=await list(author.token);
  assert.deepEqual(page.groupKeys,['steam:292030']);
  assert.equal(page.myAvatar,148);
  assert.equal(page.items[0].revision,card.revision);
  assert.equal((await list(other.token)).items[0].avatar,148);
  assert.equal((await list()).myAvatar,undefined);
  const legacy=await list(author.token,{});
  assert.equal(legacy.items[0].avatar,undefined);
  assert.equal(legacy.myAvatar,undefined);
  assert.equal(legacy.groupKeys,undefined);
  await me(author.token,0);
  assert.equal((await list()).items[0].avatar,0);
});

test('account nicknames are reversible overlays and do not change old shares', async t => {
  const f=fixture(t), owner=await f.login(), other=await f.login('viewer@example.com');
  const h={'x-rtxfg-author-name':'1'};
  const profile=(token,nickname)=>f.call(nickname===undefined?'GET':'PUT','/v1/me/profile',
    nickname===undefined?null:{nickname},token,'qa',16,h);
  const submit={submission:randomUUID(),content:{...content(),authorName:'旧署名'}};
  const post=()=>f.call('POST','/v1/recipes',submit,owner.token,'qa',16,h);
  const card=await post(), path='/v1/recipes/'+card.id;
  const get=(headers=h)=>f.call('GET',path,null,other.token,'qa',16,headers);
  assert.deepEqual(await profile(owner.token),{avatar:0,nickname:''});
  await reject(profile(undefined,'test'),'login_required');
  await reject(f.call('PUT','/v1/me/profile',{user:other.user.id,nickname:'test'},owner.token),'unsupported_field');
  for(const name of ['a\nb','\u200B','  ','demo@example.com','\u2028']) await reject(profile(owner.token,name),'invalid_nickname');
  await reject(profile(owner.token,'星'.repeat(33)),'invalid_text');
  await reject(profile(owner.token,'https://example.org'),'private_or_unsafe_text');
  assert.deepEqual(await profile(owner.token,'  小南瓜🎃  '),{avatar:0,nickname:'小南瓜🎃'});
  assert.equal((await profile(other.token)).nickname,'');
  assert.equal((await get()).content.authorName,'小南瓜🎃');
  assert.equal((await get({})).content.authorName,undefined);
  const modern={...h,accept:'application/json, application/vnd.rtxfg.cards-v2+json, application/vnd.rtxfg.profile-v1+json'};
  assert.equal((await get(modern)).ownSignature, undefined);
  assert.equal((await f.call('GET',path,null,owner.token,'qa',16,h)).ownSignature,undefined);
  assert.equal((await f.call('GET',path,null,owner.token,'qa',16,modern)).ownSignature,'旧署名');
  assert.equal((await f.call('GET',path,null,undefined,'qa',16,modern)).ownSignature,undefined);
  const repeated=await post();
  assert.equal(repeated.revision,card.revision);
  assert.equal(repeated.updatedAt,card.updatedAt);
  const edit={...(await get()).content,notes:'修改备注'};
  await f.call('PUT',path,{revision:card.revision,content:edit},owner.token,'qa',16,h);
  await profile(owner.token,'');
  assert.equal((await get()).content.authorName,'旧署名');
  assert.equal((await get()).content.notes,'修改备注');
});

test('share aliases match the desktop model list and preserve old edits',async t=>{
  const rust=readFileSync(new URL('../../rust/src/gpu_models.rs',import.meta.url),'utf8');
  const names=[...rust.matchAll(/^\s*"(NVIDIA [^"]+)",/gm)].map(m=>m[1]);
  assert.ok(names.length>400);
  assert.deepEqual([...gpuModels],names,'Recreate gpu-models.mjs before deploying updated models');
  for(const model of names) assert.equal(recipe({...content(),gpuAlias:model}).gpuAlias,model);
  for(const bad of ['NVIDIA GeForce RTX 5090\n','nvidia cmp 40hx','NVIDIA invented', 12,{},null]) {
    assert.throws(()=>recipe({...content(),gpuAlias:bad}),/invalid_gpu_alias/);
  }
  const f=fixture(t), author=await f.login(), v2={accept:'application/vnd.rtxfg.cards-v2+json'};
  const draft={...content(),gpuAlias:'NVIDIA CMP 40HX'};
  const row=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:draft},author.token,'local',16,v2);
  const route='/v1/recipes/'+row.id;
  const old=await f.call('GET',route,null,author.token,'local',16);
  assert.equal(old.content.gpuAlias,'unknown');
  await f.call('PUT',route,{revision:old.revision,content:{...old.content,title:'Updated'}},author.token,'local',16);
  const kept=await f.call('GET',route,null,author.token,'local',16,v2);
  assert.equal(kept.content.gpuAlias,'NVIDIA CMP 40HX');
  const changed=await f.call('PUT',route,{revision:kept.revision,content:{...old.content,gpuAlias:'rtx4060'}},author.token,'local',16);
  assert.equal(changed.content.gpuAlias,'rtx4060');
});

test('subtitle and CPU can be cleared and survive edits in old versions',async t=>{
  const f=fixture(t), author=await f.login(), v2={accept:'application/vnd.rtxfg.cards-v2+json'};
  const data={...content(),subtitle:' 2K 画质优先 ',cpuModel:' Ryzen 5 7500F '};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:data},author.token,'local',16,v2);
  const route='/v1/recipes/'+posted.id;
  const old=await f.call('GET',route,null,author.token,'local',16);
  assert.equal(old.content.cpuModel,undefined);
  assert.equal(old.content.subtitle,undefined);
  await f.call('PUT',route,{revision:old.revision,content:{...old.content,title:'新标题'}},author.token,'local',16);
  const kept=await f.call('GET',route,null,author.token,'local',16,v2);
  assert.equal(kept.content.cpuModel,'Ryzen 5 7500F');
  assert.equal(kept.content.subtitle,'2K 画质优先');
  const cleared=await f.call('PUT',route,{revision:kept.revision,content:{...kept.content,cpuModel:'',subtitle:''}},author.token,'local',16,v2);
  assert.equal(cleared.content.cpuModel,undefined);
  assert.equal(cleared.content.subtitle,undefined);
  for(const key of ['subtitle','cpuModel']) for(const value of ['x'.repeat(81),'A\nB','https://example.org','D:\\games','a\u2028b',{}])
    assert.throws(()=>recipe({...data,[key]:value}));
});

test('mobile share profiles and a tutorial round-trip through new and edited cards', async t => {
  const f = fixture(t), user = await f.login();
  const headers = {'x-rtxfg-creator-links':'1'};
  const links = {douyin:'https://www.douyin.com/user/MS4_example', bilibili:'https://space.bilibili.com/42',
    tutorial:'https://v.douyin.com/ExampleVideo/'};
  const created = await f.call('POST','/v1/recipes',{submission:randomUUID(), content:{...content(),links}},user.token,'test-ip',16,headers);
  const path = '/v1/recipes/'+created.id;
  const browse = () => f.call('GET',path,null,undefined,'visitor',16,headers);
  assert.deepEqual((await browse()).content.links, links);
  const edited = {...links, tutorial:'https://b23.tv/ExampleVideo'};
  await f.call('PUT',path,{revision:created.revision,content:{...content(),links:edited}},user.token,'test-ip',16,headers);
  assert.deepEqual((await browse()).content.links, edited);
});

test('NetEase official-client editions survive publishing, old readers and edits in the same game', async t => {
  const f = fixture(t);
  const user = await f.login();
  const game = { id: 'steam:1203220', name: '永劫无间' };
  const setup = { ...content(), game, platform: 'standalone', edition: '网易官服 / 国服 1.0' };
  const posted = await f.call('POST', '/v1/recipes', { submission: randomUUID(), content: setup }, user.token, 'test-ip', 16);
  const path = '/v1/recipes/' + posted.id;
  const legacy = await f.call('GET', path, null, user.token, 'test-ip', 4);
  assert.equal(legacy.content.platform, 'standalone');
  assert.equal(legacy.content.edition, setup.edition);
  await f.call('PUT', path, { revision: 1, content: { ...setup, edition: '网易官服 / 国服 1.1' } }, user.token, 'test-ip', 16);
  const page = await f.call('GET', '/v1/recipes?game=' + game.id, null, undefined, 'visitor', 16);
  assert.equal(page.items.length, 1);
  assert.equal(page.items[0].id, posted.id);
  assert.equal(page.items[0].content.edition, '网易官服 / 国服 1.1');
});

test('Encore 2.8 validates flow scale and never converts a new spatial engine on older clients',async t=>{
  const f=fixture(t),u=await f.login();
  const old={'x-rtxfg-encore270':'1','x-rtxfg-encore250':'1','x-rtxfg-encore240':'1'};
  const modern={...old,accept:'application/json, application/vnd.rtxfg.encore280+json'};
  const request=(method,path,body,headers)=>f.call(method,path,body,u.token,'test-ip',16,headers);
  assert.equal((await request('GET','/v1/capabilities',null,modern)).encore280,1);
  const setup={...content(),patchVersion:'2.8.0',presets:{schema:1,profile:'rtx_encore_json_v4',
    values:{fgFlowScale:'50',dlssgQuickWarmup:'0',smoothMotionLowLatency:'1',rrPerformance:'0',dlssWithoutGameDlssEngine:'mwsr'},
    defaults:{fgFlowScale:'100',dlssgQuickWarmup:'1',smoothMotionLowLatency:'0',rrPerformance:'1',dlssWithoutGameDlssEngine:'dlss'}}};
  const change=(key,value,part='values')=>{
    const s=structuredClone(setup); s.presets[part][key]=value; return s;
  };
  for (const part of ['values','defaults']) {
    for(const value of ['33','50','100']) recipe(change('fgFlowScale',value,part));
    for(const value of ['32','101','50.5','5e1','+33',33,false,null]) assert.throws(()=>recipe(change('fgFlowScale',value,part)));
    for(const k of ['dlssgQuickWarmup','smoothMotionLowLatency']) {
      for(const value of ['true','false','2',true,1]) assert.throws(()=>recipe(change(k,value,part)));
    }
  }
  for (const engine of ['mwsr','sgsr','mwsr-quality']) {
    const draft=change('dlssWithoutGameDlssEngine',engine);
    assert.throws(()=>recipe({...draft,patchVersion:'2.7.0'}));
    const posted=await request('POST','/v1/recipes',{submission:randomUUID(),content:draft},modern);
    const path='/v1/recipes/'+posted.id;
    assert.deepEqual(posted.content.presets,draft.presets);
    const visible=(await request('GET',path,null,old)).content;
    if(engine==='mwsr') {
      assert.deepEqual(visible.presets.values,{rrPerformance:'0',dlssWithoutGameDlssEngine:'mwsr'});
      visible.presets.values.rrPerformance='1';
      draft.presets.values.rrPerformance='1';
    } else assert.equal(visible.presets,undefined);
    await request('PUT',path,{revision:1,content:{...visible,notes:'Updated notes'}},old);
    const after=(await request('GET',path,null,modern)).content;
    assert.equal(after.notes,'Updated notes');
    assert.deepEqual(after.presets,draft.presets);
  }
});

test('OptiScaler 0.10.19 pairs its own acceleration package, preserving it on earlier edits',async t=>{
  const f=fixture(t),user=await f.login();
  const old={'x-rtxfg-optiscaler-nr':'1','x-rtxfg-optiscaler-sl':'1',
    accept:'application/json, application/vnd.rtxfg.opti-accel-v1+json, application/vnd.rtxfg.opti01017+json'};
  const modern={...old,accept:old.accept+', application/vnd.rtxfg.opti01019+json'};
  const request=(method,path,body,headers)=>f.call(method,path,body,user.token,'test-ip',16,headers);
  assert.equal((await request('GET','/v1/capabilities',null,modern)).opti01019,1);
  const ext={kind:'optiscaler-srrr',source:'managed',versions:['0.10.19'],packageVersion:'0.10.19'};
  const sl={kind:'optiscaler-sl',source:'managed',versions:['2.14.16'],packageVersion:'2.14.16'};
  const draft={...content(),scheme:'optiscaler-nr-presr-mfg',patchVersion:'0.10.19',entries:['dxgi.dll'],
    runtimes:{schema:1,components:[sl,ext]}};
  assert.throws(()=>recipe({...draft,patchVersion:'0.10.17'}));
  assert.throws(()=>recipe({...draft,runtimes:{schema:1,components:[{...ext,versions:['0.10.17']}]}}));
  const posted=await request('POST','/v1/recipes',{submission:randomUUID(),content:draft},modern);
  const path='/v1/recipes/'+posted.id;
  const visible=(await request('GET',path,null,old)).content;
  assert.deepEqual(visible.runtimes.components,[sl]);
  await request('PUT',path,{revision:1,content:{...visible,title:'Updated title'}},old);
  const after=(await request('GET',path,null,modern)).content;
  assert.deepEqual(after.runtimes,posted.content.runtimes);
  assert.equal(after.runtimes.components.length,2);
});

test('OptiScaler 0.10.19 keeps internal settings when an older client edits a visible field',async t=>{
  const f=fixture(t),user=await f.login();
  const old={'x-rtxfg-optiscaler-nr':'1',accept:'application/vnd.rtxfg.opti01017+json'};
  const modern={...old,accept:old.accept+', application/vnd.rtxfg.opti01019+json'};
  const call=(method,path,body,headers)=>f.call(method,path,body,user.token,'test-ip',16,headers);
  const values={opti_mfg_unlock:'true',opti_mfg_device:'turing-ampere',ampere_mfg_mode:'Internal',
    ampere_mfg_frames:'5',opti_dlssg_ratio:'3',fg_input:'fsrfg'};
  const defaults={opti_mfg_unlock:'auto',opti_mfg_device:'auto',ampere_mfg_mode:'External',
    ampere_mfg_frames:'3',opti_dlssg_ratio:'auto',fg_input:'auto'};
  const presets={schema:1,profile:'optiscaler_nr_ini',values,defaults};
  const draft={...content(),scheme:'optiscaler-nr-presr-mfg',patchVersion:'0.10.19',entries:['dxgi.dll'],presets};
  assert.throws(()=>recipe({...draft,patchVersion:'0.10.17'}));
  for(const [key,value] of [['opti_dlssg_ratio','6'],['ampere_mfg_frames','99'],['ampere_mfg_mode','Other'],
    ['opti_mfg_device','gpu'],['opti_mfg_unlock','1']])
    assert.throws(()=>recipe({...draft,presets:{...presets,values:{...values,[key]:value}}}));
  const posted=await call('POST','/v1/recipes',{submission:randomUUID(),content:draft},modern);
  const path='/v1/recipes/'+posted.id;
  const visible=(await call('GET',path,null,old)).content;
  assert.deepEqual(visible.presets,{...presets,values:{fg_input:'fsrfg'},defaults:{fg_input:'auto'}});
  visible.presets.values.fg_input='upscaler';
  await call('PUT',path,{revision:1,content:visible},old);
  const after=(await call('GET',path,null,modern)).content;
  assert.deepEqual(after.presets,{...presets,values:{...values,fg_input:'upscaler'}});
});

test('Encore 2.7 retains RR performance on old clients without losing visible edits',async t=>{
  const f=fixture(t),u=await f.login();
  const modern={'x-rtxfg-encore270':'1'};
  const setup={...content(),patchVersion:'2.7.0',presets:{schema:1,profile:'rtx_encore_json_v4',
    values:{dlssRrPreset:'f',rrPerformance:'0'},defaults:{dlssRrPreset:'game',rrPerformance:'1'}}};
  const request=(method,path,body,headers)=>f.call(method,path,body,u.token,'test-ip',16,headers);
  assert.equal((await request('GET','/v1/capabilities',null,modern)).encore270,1);
  assert.throws(()=>recipe({...setup,patchVersion:'2.6.0'}));
  const invalid=structuredClone(setup);
  invalid.presets.values.rrPerformance='2';
  assert.throws(()=>recipe(invalid));
  const posted=await request('POST','/v1/recipes',{submission:randomUUID(),content:setup},modern);
  const path='/v1/recipes/'+posted.id;
  assert.deepEqual(posted.content.presets,setup.presets);
  const old=(await request('GET',path,null,{})).content;
  assert.deepEqual(old.presets.values,{dlssRrPreset:'f'});
  assert.deepEqual(old.presets.defaults,{dlssRrPreset:'game'});
  old.presets.values.dlssRrPreset='e';
  await request('PUT',path,{revision:1,content:old},{});
  const updated=(await request('GET',path,null,modern)).content;
  assert.deepEqual(updated.presets.values,{dlssRrPreset:'e',rrPerformance:'0'});
  assert.deepEqual(updated.presets.defaults,setup.presets.defaults);
  await request('PUT',path,{revision:2,content:{...old,patchVersion:'2.5.3'}},{});
  assert.deepEqual((await request('GET',path,null,modern)).content.presets,old.presets);
});

test('MWSR and Pipo settings survive legacy reads and edits without mixing forks',async t=>{
  const f=fixture(t),u=await f.login();
  const modern={'x-rtxfg-encore250':'1','x-rtxfg-pipo042':'1'};
  const mwsr={...content(),patchVersion:'2.5.0',presets:{schema:1,profile:'rtx_encore_json_v4',
    values:{dlssWithoutGameDlssEngine:'mwsr'},defaults:{dlssWithoutGameDlssEngine:'dlss'}}};
  const pipo={...content(),scheme:'pipo-sm86-10',patchVersion:'0.4.2-pipo',entries:['version.dll'],
    presets:{schema:1,profile:'upstream041',values:{optimized:'1',preset:'A'},defaults:{optimized:'2',preset:'C'}}};
  for(const c of [mwsr,pipo]){
    const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',16,modern);
    const path='/v1/recipes/'+posted.id;
    assert.deepEqual(posted.content.presets,c.presets);
    const legacy=await f.call('GET',path,null,u.token,'test-ip',16);
    assert.equal(legacy.content.presets,undefined);
    await f.call('PUT',path,{revision:1,content:{...legacy.content,notes:'Updated note'}},u.token,'test-ip',16);
    assert.deepEqual((await f.call('GET',path,null,u.token,'test-ip',16,modern)).content.presets,c.presets);
  }
  assert.throws(()=>recipe({...mwsr,patchVersion:'2.4.2'}));
  assert.deepEqual(recipe({...pipo,entries:['version.dll','dxgi.dll']}).entries,['version.dll','dxgi.dll']);
  assert.throws(()=>recipe({...pipo,entries:['version.dll','version.dll']}));
  assert.throws(()=>recipe({...pipo,scheme:'pipotoufik-mfg-vulkan-sm86-7'}));
});

test('4.3.60 retains the 0.4.2 compatibility receipt when sharing stock settings',()=>{
  const draft={...content(),scheme:'dlssg-0.4.2-stock-compat',patchVersion:'0.4.2',entries:['version.dll'],
    presets:{schema:1,profile:'upstream041',values:{optimized:'1',preset:'A'},defaults:{optimized:'1',preset:'C'}}};
  assert.deepEqual(recipe(draft).presets,draft.presets);
  assert.throws(()=>recipe({...draft,patchVersion:'0.4.1'}),/invalid_patch_version/);
  assert.throws(()=>recipe({...draft,entries:['OptiScaler.asi']}),/invalid_entries/);
});

for (const patchVersion of ['0.4.2','0.4.3','0.4.3+bugfix.2']) {
test(`Where Winds Meet kit ${patchVersion} survives sharing and editing; older clients see only complete compatible cards`,async t=>{
  const f=fixture(t),user=await f.login(),headers={'x-rtxfg-yanyun-nr':'1'};
  const modern=(method,path,body)=>f.call(method,path,body,user.token,'test-ip',16,headers);
  const old=(method,path,body)=>f.call(method,path,body,user.token,'test-ip',16);
  const component={kind:'yanyun-nr',source:'managed',packageVersion:'1.0.0',versions:['310.9.16']};
  const draft={...content(),game:{id:'steam:3564740',name:'燕云十六声'},scheme:'upstream-0.3.5-310-9',
    patchVersion,entries:['version.dll'],runtimes:{schema:1,components:[component]}};
  assert.equal((await modern('GET','/v1/capabilities')).yanyunNr,1);
  assert.doesNotThrow(()=>recipe({...draft,scheme:'rtxfg-0.4.1-dx12-vulkan',patchVersion:'0.4.2+rtxfg.3'}));
  for(const change of [{entries:['dxgi.dll']},{scheme:content().scheme},{patchVersion:'0.4.1'},{neuralRuntime:'310.9.16'},
    {runtimes:{schema:1,components:[{...component,packageVersion:'1.0.1'}]}},
    {runtimes:{schema:1,components:[component,{kind:'nr',source:'game',versions:['310.9.16']}]}}]) {
    assert.throws(()=>recipe({...draft,...change}));
  }
  const plain={...draft,title:'仅安装基础补丁'};delete plain.runtimes;
  const post=content=>({submission:randomUUID(),content});
  await reject(old('POST','/v1/recipes',post(draft)),'client_update_required');
  const card=await modern('POST','/v1/recipes',post(draft));
  const path='/v1/recipes/'+card.id,list='/v1/recipes?game='+draft.game.id;
  assert.deepEqual((await modern('GET',path)).content.runtimes,draft.runtimes);
  const ordinary=await old('POST','/v1/recipes',post(plain));
  assert.equal((await modern('GET',list)).total,2);
  assert.deepEqual((await old('GET',list)).items.map(c=>c.id),[ordinary.id]);
  assert.equal((await old('GET',list+'&mine=1')).total,1);
  assert.equal((await old('GET','/v1/games?q='+draft.game.id)).items[0].recipes,1);
  assert.equal((await modern('GET','/v1/games?q='+draft.game.id)).items[0].recipes,2);
  assert.equal((await old('GET',list+'&offset=1')).items.length,0);
  await reject(old('GET',path),'client_update_required');
  await reject(old('PUT',path,{revision:1,content:plain}),'client_update_required');
  const updated=await modern('PUT',path,{revision:1,content:{...draft,notes:'已复测'}});
  assert.equal(updated.revision,2);assert.deepEqual(updated.content.runtimes,draft.runtimes);
  await modern('PUT',path,{revision:2,content:plain});
  assert.equal((await old('GET',list)).total,2);
});
}

test('native Streamline and multiple loaders round trip without losing the SDK on a legacy edit', async t=>{
  const f=fixture(t),u=await f.login();
  const modern={'x-rtxfg-native-streamline':'1','x-rtxfg-pipo042':'1'};
  const sl={kind:'streamline',source:'managed',versions:['2.14.16'],packageVersion:'2.14.16'};
  const draft={...content(),scheme:'pipo-sm86-10',patchVersion:'0.4.2-pipo',entries:['version.dll','dxgi.dll'],runtimes:{schema:1,components:[sl]}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:draft},u.token,'test-ip',16,modern);
  const path='/v1/recipes/'+posted.id;
  assert.deepEqual(posted.content.runtimes.components,[sl]);
  const old=await f.call('GET',path,null,u.token,'test-ip',16);
  assert.equal(old.content.runtimes,undefined);
  await f.call('PUT',path,{revision:1,content:{...old.content,notes:'Updated note'}},u.token,'test-ip',16);
  assert.deepEqual((await f.call('GET',path,null,u.token,'test-ip',16,modern)).content.runtimes.components,[sl]);
  assert.throws(()=>recipe({...draft,runtimes:{schema:1,components:[{...sl,packageVersion:'9.9.9'}]}}));
});

test('ANR parameter shares round trip without breaking legacy clients',async t=>{
  const f=fixture(t),u=await f.login(),modern={'x-rtxfg-anr':'1'};
  const c={...content(),scheme:'anr-fg',patchVersion:'0.0.15-B15',entries:['dxgi.dll'],
    presets:{schema:1,profile:'anr_fg_b15',values:{max_generated:'3',scene_cut:'0',path:'auto'},
      defaults:{max_generated:'5',scene_cut:'1',path:'auto'}}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',16,modern);
  assert.deepEqual(posted.content.presets,c.presets);
  const path='/v1/recipes/'+posted.id;
  const old=await f.call('GET',path,null,u.token,'test-ip',16);
  assert.equal(old.content.presets,undefined);
  old.content.notes='Old client edit';
  await f.call('PUT',path,{revision:1,content:old.content},u.token,'test-ip',16);
  assert.deepEqual((await f.call('GET',path,null,u.token,'test-ip',16,modern)).content.presets,c.presets);
  // B16 changes model weights, not the parameter protocol. Keep prior votes/data.
  const b16 = {...c, patchVersion:'0.0.16-B16'};
  const updated = await f.call('PUT',path,{revision:2,content:b16},u.token,'test-ip',16,modern);
  assert.equal(updated.content.patchVersion,'0.0.16-B16');
  assert.deepEqual(updated.content.presets,c.presets);
  assert.throws(()=>recipe({...c,entries:['dxgi.dll','winmm.dll']}));
  const bad=structuredClone(c);bad.presets.values.path='C:/users/secret';
  assert.throws(()=>recipe(bad));
  assert.equal((await f.call('GET','/v1/capabilities')).anr,1);
});

test('Encore 2.4 placements and scale stay private to capable clients and survive old edits',async t=>{
  const f=fixture(t),u=await f.login(),modern={'x-rtxfg-encore240':'1'};
  const c={...shared(),patchVersion:'2.4.0',presets:{schema:1,profile:'rtx_encore_json_v4',
    values:{nrPass1Placement:'before-sr',nrPass2Placement:'present',dlssCustomScale:'33'},
    defaults:{nrPass1Placement:'inherit',nrPass2Placement:'inherit',dlssCustomScale:'67'}}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',16,modern);
  assert.deepEqual(posted.content.presets,c.presets);
  const path='/v1/recipes/'+posted.id;
  const old=await f.call('GET',path,null,u.token,'test-ip',16);
  assert.equal(old.content.presets,undefined);
  old.content.notes='Edited by an older client';
  await f.call('PUT',path,{revision:1,content:old.content},u.token,'test-ip',16);
  assert.deepEqual((await f.call('GET',path,null,u.token,'test-ip',16,modern)).content.presets,c.presets);
  assert.throws(()=>recipe({...c,patchVersion:'2.3.0'}));
  for(const value of ['32','101','NaN']) {
    const bad=structuredClone(c);bad.presets.values.dlssCustomScale=value;
    assert.throws(()=>recipe(bad));
  }
  const scaleOnly={...c,presets:{schema:1,profile:c.presets.profile,
    values:{dlssCustomScale:'49'},defaults:{dlssCustomScale:'67'}}};
  assert.throws(()=>recipe({...scaleOnly,patchVersion:'2.3.0'}));
  const second=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:scaleOnly},u.token,'test-ip',16,modern);
  assert.equal((await f.call('GET','/v1/recipes/'+second.id,null,u.token,'test-ip',16)).content.presets,undefined);
  assert.equal((await f.call('GET','/v1/capabilities')).encore240,1);
});

test('Encore 2.3 settings round trip and legacy edits retain hidden parameters',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...shared(),patchVersion:'2.3.0',presets:{schema:1,profile:'rtx_encore_json_v4',values:{nrPlacement:'present',presentOpticalFlow:'game',dlssWithoutGameDlssEngine:'fsr1',nrExposureMode:'measured',xefgSourcePacingMode:'manual',xefgSourcePacingLossPercent:'6',xefgSourcePacingManualDetection:'0',xefgSourcePacingManualAdjustments:'1'},defaults:{nrPlacement:'after-sr',presentOpticalFlow:'game',dlssWithoutGameDlssEngine:'dlss',nrExposureMode:'auto',xefgSourcePacingMode:'auto',xefgSourcePacingLossPercent:'4',xefgSourcePacingManualDetection:'1',xefgSourcePacingManualAdjustments:'1'}}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',16);
  assert.deepEqual(posted.content.presets,c.presets);
  const path='/v1/recipes/'+posted.id;
  let revision=1;
  for(const protocol of [8,12,14,15]) {
    const old=await f.call('GET',path,null,u.token,'test-ip',protocol);
    assert.equal(old.content.presets,undefined);
    old.content.notes='Legacy edit '+protocol;
    await f.call('PUT',path,{revision:revision++,content:old.content},u.token,'test-ip',protocol);
    assert.deepEqual((await f.call('GET',path,null,u.token,'test-ip',16)).content.presets,c.presets);
  }
  assert.throws(()=>recipe({...c,patchVersion:'2.2.0'}));
  for(const invalid of ['-1','31','4.5']) {
    const bad=structuredClone(c);bad.presets.values.xefgSourcePacingLossPercent=invalid;
    assert.throws(()=>recipe(bad));
  }
  assert.equal((await f.call('GET','/v1/capabilities')).encore230,1);
});

test('Encore 2.1 source pacing is gated and retained when older clients edit metadata',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...shared(),patchVersion:'2.1.0',presets:{schema:1,profile:'rtx_encore_json_v4',values:{xefgSourcePacing:'0'},defaults:{xefgSourcePacing:'1'}}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',14);
  assert.deepEqual(posted.content.presets,c.presets);
  let revision=posted.revision;
  for(const protocol of [8,12,13]) {
    const path='/v1/recipes/'+posted.id;
    const old=await f.call('GET',path,null,u.token,'test-ip',protocol);
    assert.equal(old.content.presets,undefined);
    old.content.notes='Edited with protocol '+protocol;
    await f.call('PUT',path,{revision:revision++,content:old.content},u.token,'test-ip',protocol);
    const current=await f.call('GET',path,null,u.token,'test-ip',14);
    assert.deepEqual(current.content.presets,c.presets);
  }
  assert.throws(()=>recipe({...c,patchVersion:'2.0.1'}));
  assert.equal((await f.call('GET','/v1/capabilities')).encore210,1);
});

test('Encore 2 shares stay isolated from old clients and preserve local learning privacy',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...shared(),patchVersion:'2.0.1',presets:{schema:1,profile:'rtx_encore_json_v4',values:{flipMeteringBypass:'auto',frameGenerationWithoutGameFg:'1',dlssRenderScale:'ultra'},defaults:{flipMeteringBypass:'auto',frameGenerationWithoutGameFg:'0',dlssRenderScale:'game'}},runtimes:{schema:1,components:[{kind:'encorefg',source:'managed',versions:['2.14.16','310.9.16'],packageVersion:'2.14.16'}]}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',13);
  assert.deepEqual(posted.content.presets,c.presets);
  assert.deepEqual(posted.content.runtimes,c.runtimes);
  const path='/v1/recipes/'+posted.id;
  let revision=1;
  for(const protocol of [8,11,12]){
    const old=await f.call('GET',path,null,u.token,'test-ip',protocol);
    assert.equal(old.content.presets,undefined);assert.equal(old.content.runtimes,undefined);
    old.content.notes='Older client edit '+protocol;
    await f.call('PUT',path,{revision:revision++,content:old.content},u.token,'test-ip',protocol);
    const current=await f.call('GET',path,null,u.token,'test-ip',13);
    assert.deepEqual(current.content.presets,c.presets);assert.deepEqual(current.content.runtimes,c.runtimes);
  }
  assert.throws(()=>recipe({...c,patchVersion:'1.6.0'}));
  const bad=structuredClone(c);bad.presets.values.flipMeteringLearned='bypass';bad.presets.defaults.flipMeteringLearned='bypass';
  assert.throws(()=>recipe(bad));
  const partial=structuredClone(c);partial.runtimes.components[0].versions.pop();assert.throws(()=>recipe(partial));
  assert.equal((await f.call('GET','/v1/capabilities')).encore200,1);
});

test('Encore 1.5.3 sharing gates V-Sync, RR2 and retired Turing; old editors preserve unseen settings',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...shared(),patchVersion:'1.5.3',presets:{schema:1,profile:'rtx_encore_json_v4',values:{vsync:'on',dlssRrPreset:'f'},defaults:{vsync:'game',dlssRrPreset:'game'}}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',12);
  assert.deepEqual(posted.content.presets,c.presets);
  let revision=posted.revision;
  for(const protocol of [8,9,10,11]) {
    const path='/v1/recipes/'+posted.id;
    const old=await f.call('GET',path,null,u.token,'test-ip',protocol);
    assert.equal(Object.hasOwn(old.content,'presets'),false);
    old.content.notes='Legacy metadata edit '+protocol;
    await f.call('PUT',path,{revision,content:old.content},u.token,'test-ip',protocol);
    revision++;
    const current=await f.call('GET',path,null,u.token,'test-ip',12);
    assert.deepEqual(current.content.presets,c.presets);
  }
  assert.throws(()=>recipe({...c,patchVersion:'1.5.2'}));
  const sync=structuredClone(c);delete sync.presets.values.dlssRrPreset;delete sync.presets.defaults.dlssRrPreset;
  assert.equal(recipe({...sync,patchVersion:'1.5.2'}).presets.values.vsync,'on');
  assert.throws(()=>recipe({...sync,patchVersion:'1.5.1'}));
  const legacy={schema:1,profile:c.presets.profile,values:{vsyncOff:'1',smoothMotionTuringVariant:'v1'},defaults:{vsyncOff:'0',smoothMotionTuringVariant:'v1'}};
  assert.deepEqual(recipe({...c,patchVersion:'1.5.0',presets:legacy}).presets,legacy);
  assert.throws(()=>recipe({...c,patchVersion:'1.5.1',presets:legacy}));
  assert.equal((await f.call('GET','/v1/capabilities')).encore153,1);
});

test('Encore 1.5 Tensor settings stay independent and old clients preserve unseen fields',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...shared(),patchVersion:'1.5.0',presets:{schema:1,profile:'rtx_encore_json_v4',values:{xessTensorCores:'1',xefgTensorCores:'0',frameGenerationEngine:'dlss-fg'},defaults:{xessTensorCores:'0',xefgTensorCores:'0',frameGenerationEngine:'game'}}};
  const post=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',11);
  assert.deepEqual(post.content.presets,c.presets);
  const path='/v1/recipes/'+post.id;
  const old=await f.call('GET',path,null,u.token,'test-ip',10);
  assert.equal(Object.hasOwn(old.content,'presets'),false);
  old.content.notes='Older client updates notes';
  await f.call('PUT',path,{revision:1,content:old.content},u.token,'test-ip',10);
  const current=await f.call('GET',path,null,u.token,'test-ip',11);
  assert.deepEqual(current.content.presets,c.presets);
  assert.throws(()=>recipe({...c,patchVersion:'1.4.7'}));
  const dlss={...c,patchVersion:'1.4.5',presets:{schema:1,profile:c.presets.profile,values:{frameGenerationEngine:'dlss-fg'},defaults:{frameGenerationEngine:'game'}}};
  assert.throws(()=>recipe(dlss));
  assert.equal(recipe({...dlss,patchVersion:'1.4.6'}).presets.values.frameGenerationEngine,'dlss-fg');
  assert.equal((await f.call('GET','/v1/capabilities')).encore150,1);
});

test('MFG 1.6.1 compatibility shares, edits and retains feedback without breaking old readers',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...content(),scheme:'mfg-unlocker-1.6.1-compat',patchVersion:'1.6.1',entries:['version.dll'],presets:{schema:1,profile:'rtxmfg_universal_133',values:{rtx_mode:'3'},defaults:{rtx_mode:'2'}}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',10);
  assert.deepEqual(posted.content.presets,c.presets);
  const path='/v1/recipes/'+posted.id;
  const voter=await f.login('voter@example.com');
  await f.call('PUT',path+'/vote',{revision:1,value:1},voter.token,'test-ip',10);
  for(const protocol of [false,5,6,7,8,9]) {
    const old=await f.call('GET','/v1/recipes?game=steam:292030',null,null,'test-ip',protocol);
    assert.equal(old.items.length,1);
    assert.equal(old.items[0].content.scheme,c.scheme);
    assert.equal(Object.hasOwn(old.items[0].content,'presets'),false);
  }
  const old=(await f.call('GET',path,null,u.token,'test-ip',9)).content;
  old.notes='旧版只修改备注';
  await f.call('PUT',path,{revision:1,content:old},u.token,'test-ip',9);
  const saved=await f.call('GET',path,null,u.token,'test-ip',10);
  assert.deepEqual(saved.content.presets,c.presets);
  saved.content.presets.values.rtx_mode='4';
  const updated=await f.call('PUT',path,{revision:2,content:saved.content},u.token,'test-ip',10);
  assert.equal(updated.content.presets.values.rtx_mode,'4');
  assert.equal(updated.id,posted.id);
  assert.equal(updated.likes,1);
  assert.equal((await f.call('GET','/v1/capabilities')).mfg161,1);
  assert.throws(()=>recipe({...c,patchVersion:'1.7.0'}));
  for(const key of ['rtx_nr','rtx_xemfg','rtx_opti_ui','logDirectory']) {
    const bad=structuredClone(c);bad.presets.values[key]='1';bad.presets.defaults[key]='0';
    assert.throws(()=>recipe(bad),key);
  }
  assert.throws(()=>recipe({...c,neuralRuntime:'310.9.16'}));
  assert.throws(()=>recipe({...c,runtimes:{schema:1,components:[{kind:'xess_fg',source:'managed',versions:['3.0.2']}]}}));
  for(const runtimes of [null,{}, {schema:1,components:null}]) {
    assert.throws(()=>recipe({...c,runtimes}),e=>e.status===400);
  }
  const plugin=recipe({...c,entries:['OptiScaler/plugins/MFGUnlocker.asi']});
  assert.equal(plugin.presets.values.rtx_mode,'3');
  const modern=structuredClone(c);modern.scheme='rtx40mfg-1.3.3-hf2';modern.patchVersion='1.7.0';modern.presets.values.rtx_nr='1';modern.presets.defaults.rtx_nr='0';
  assert.equal(recipe(modern).presets.values.rtx_nr,'1');
  await f.call('DELETE',path,{revision:3},u.token,'test-ip',10);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:292030',null,null,'test-ip',10)).items.length,0);
});

test('Long notes are Unicode bounded, old readers get a safe excerpt and cannot erase the rest',async t=>{
  const f=fixture(t),u=await f.login();
  const full={...complete(),notes:'游戏🙂'.repeat(1666)+'完成'};
  assert.equal([...full.notes].length,5000);
  assert.throws(()=>recipe({...full,notes:full.notes+'多'}));
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:full},u.token,'test-ip',8);
  assert.equal(posted.content.notes,full.notes);
  assert.deepEqual(posted.content.presets,full.presets);
  assert.deepEqual(posted.content.runtimes,recipe(full).runtimes);
  const path='/v1/recipes/'+posted.id;
  for(const protocol of [false,2,3,4,5,6,7]) {
    const old=await f.call('GET',path,null,u.token,'test-ip',protocol);
    assert.equal([...old.content.notes].length,500);
    assert.ok(old.content.notes.endsWith('[完整备注请使用新版管理器查看]'));
  }
  const old=await f.call('GET',path,null,u.token,'test-ip',7);
  old.content.title='旧版编辑标题';
  await f.call('PUT',path,{revision:1,content:old.content},u.token,'test-ip',7);
  const saved=await f.call('GET',path,null,u.token,'test-ip',8);
  assert.equal(saved.content.notes,full.notes);
  await reject(f.call('PUT',path,{revision:2,content:{...old.content,notes:'只有前半段'}},u.token,'test-ip',7),'long_notes_require_update');
  const list=await f.call('GET','/v1/recipes?game=steam:292030',null,null,'test-ip',8);
  assert.equal(list.items[0].content.notes,full.notes);
  assert.equal((await f.call('GET','/v1/capabilities')).notesLimit,5000);
});
test('Complete setups keep exact runtime versions and protocol 6 cannot erase them',async t=>{
  const f=fixture(t),u=await f.login();
  const card=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:complete()},u.token,'test-ip',7);
  assert.equal(card.content.runtimes.components.length,2);
  const route='/v1/recipes/'+card.id;
  for(const old of [false,2,3,4,5,6])assert.equal(Object.hasOwn((await f.call('GET',route,null,u.token,'test-ip',old)).content,'runtimes'),false);
  const legacy=(await f.call('GET',route,null,u.token,'test-ip',6)).content;legacy.notes='旧客户端修改备注';
  await f.call('PUT',route,{revision:1,content:legacy},u.token,'test-ip',6);
  const updated=await f.call('GET',route,null,u.token,'test-ip',7);
  assert.deepEqual(updated.content.runtimes,card.content.runtimes);assert.deepEqual(updated.content.presets,card.content.presets);
  legacy.patchVersion='1.4.1';await f.call('PUT',route,{revision:2,content:legacy},u.token,'test-ip',6);
  assert.equal(Object.hasOwn((await f.call('GET',route,null,u.token,'test-ip',7)).content,'runtimes'),false);
  const meta=await f.call('GET','/v1/preset-metadata');assert.equal(meta['dlssg-transfusion-1.4.5.3'].fields.srSharpness.max,100);
});
test('Runtime inventory rejects paths, URLs, unknown keys, duplicate and oversized components',()=>{
  assert.equal(recipe(complete()).runtimes.components.length,2);
  for(const value of ['C:/Users/private','https://files.example/dll','1.2','1.2.3.4.5','9'.repeat(41)]){
    const c=complete();c.runtimes.components[0].versions=[value];assert.throws(()=>recipe(c));
  }
  for(const key of ['path','url','username']){const c=complete();c.runtimes.components[0][key]='private';assert.throws(()=>recipe(c));}
  const duplicate=complete();duplicate.runtimes.components.push(duplicate.runtimes.components[0]);assert.throws(()=>recipe(duplicate));
  const invalid=complete();invalid.runtimes.components[0].source='managed';assert.throws(()=>recipe(invalid));
  const size=complete();size.runtimes.components[0].versions=Array.from({length:9},(_,i)=>'1.0.'+i);assert.throws(()=>recipe(size));
});
test('Runtime variants are not incorrectly flagged as duplicate setups',async t=>{
  const f=fixture(t),u=await f.login('admin@example.com');
  await f.call('POST','/v1/recipes',{submission:randomUUID(),content:complete()},u.token,'test-ip',7);
  const different=complete();different.runtimes.components[0].versions=['310.9.1.0'];
  await f.call('POST','/v1/recipes',{submission:randomUUID(),content:different},u.token,'test-ip',7);
  assert.equal((await f.call('GET','/v1/admin/recipes?filter=duplicates',null,u.token)).total,0);
});
test('Parameter sharing roundtrips, preserves defaults and does not break old clients',async t=>{
  const f=fixture(t),user=await f.login();
  const card=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:shared()},user.token,'test-ip',6);
  assert.equal(card.content.presets.values.nrIntensity,'0.5');
  const route='/v1/recipes/'+card.id;
  for(const feedback of [false,2,3,4,5]){
    const old=await f.call('GET',route,null,user.token,'test-ip',feedback);
    assert.equal(Object.hasOwn(old.content,'presets'),false);
  }
  const legacy=await f.call('GET',route,null,user.token,'test-ip',5);legacy.content.notes='修改备注';
  await f.call('PUT',route,{revision:1,content:legacy.content},user.token,'test-ip',5);
  const updated=await f.call('GET',route,null,user.token,'test-ip',6);
  assert.deepEqual(updated.content.presets,card.content.presets);
  assert.equal(updated.content.notes,'修改备注');
  legacy.content.patchVersion='1.4.1';
  await f.call('PUT',route,{revision:2,content:legacy.content},user.token,'test-ip',5);
  assert.equal(Object.hasOwn((await f.call('GET',route,null,user.token,'test-ip',6)).content,'presets'),false);
});
test('Sharing rejects private, cross-project, unsupported, malformed and out-of-range parameters',()=>{
  const c=shared();assert.equal(recipe(c).presets.values.nrIntensity,'0.5');
  for(const key of ['hotkeyToggleNr','logDirectory','nvngxPath','unknown','__proto__']){
    const bad=shared();bad.presets.values=JSON.parse(JSON.stringify(bad.presets.values).slice(0,-1)+`,"${key}":"1"}`);
    assert.throws(()=>recipe(bad));
  }
  for(const value of ['NaN','Infinity','C:\\Users\\me','10000000','<script>','']){
    const bad=shared();bad.presets.values.nrIntensity=value;assert.throws(()=>recipe(bad));
  }
  const mismatch=shared();mismatch.presets.profile='upstream040';assert.throws(()=>recipe(mismatch));
  const missing=shared();delete missing.presets.defaults.nrEnabled;assert.throws(()=>recipe(missing));
  const old=shared();old.presets.values.nrOpenFast='1';old.presets.defaults.nrOpenFast='0';assert.throws(()=>recipe(old));
});
test('Delta 041 snapshots stay readable for old clients and survive their edits',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...content(),scheme:'rtxfg-0.4.1-dx12-vulkan',patchVersion:'0.4.1',
    presets:{schema:1,profile:'upstream041',values:{fg_engine:'DLSS',optimized:'1'},defaults:{fg_engine:'DLSS',optimized:'1'}}};
  const modern={'x-rtxfg-delta041':'1'};
  const created=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',16,modern);
  assert.deepEqual(created.content.presets,c.presets);
  const path='/v1/recipes/'+created.id;
  const old=await f.call('GET',path,null,u.token,'test-ip',16);
  assert.equal(Object.hasOwn(old.content,'presets'),false);
  old.content.notes='Edited by old client';
  await f.call('PUT',path,{revision:old.revision,content:old.content},u.token,'test-ip',16);
  const current=await f.call('GET',path,null,u.token,'test-ip',16,modern);
  assert.deepEqual(current.content.presets,c.presets);
  const list=await f.call('GET','/v1/recipes?game=steam:292030',null,null,'test-ip',16);
  assert.equal(Object.hasOwn(list.items[0].content,'presets'),false);
});

test('Delta 6X shares retain 4X defaults and protect older clients',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...content(),scheme:'rtxfg-0.4.1-dx12-vulkan',patchVersion:'0.4.1+rtxfg.2',
    presets:{schema:1,profile:'upstream041',values:{fg_engine:'DLSS',max_generated_frames:'5'},defaults:{fg_engine:'DLSS',max_generated_frames:'3'}}};
  const modern={'x-rtxfg-delta041':'1','x-rtxfg-delta6':'1'},legacy={'x-rtxfg-delta041':'1'};
  const created=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',16,modern);
  assert.deepEqual(created.content.presets,c.presets);
  const path='/v1/recipes/'+created.id;
  const old=await f.call('GET',path,null,u.token,'test-ip',16,legacy);
  assert.equal(old.content.presets,undefined);
  old.content.notes='Legacy note edit';
  await f.call('PUT',path,{revision:old.revision,content:old.content},u.token,'test-ip',16,legacy);
  assert.deepEqual((await f.call('GET',path,null,u.token,'test-ip',16,modern)).content.presets,c.presets);
  const xess=structuredClone(c);xess.presets.values.fg_engine='XeSS';
  assert.throws(()=>recipe(xess));
  assert.equal((await f.call('GET','/v1/capabilities')).delta6,1);
});

test('MFG 171 look parameters survive old-client metadata edits without breaking their lists',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...content(),scheme:'rtx40mfg-1.3.3-hf2',patchVersion:'1.7.1',
    presets:{schema:1,profile:'rtxmfg_universal_133',values:{rtx_nr_model:'2',rtx_nr_structure:'1.5'},defaults:{rtx_nr_model:'0',rtx_nr_structure:'1'}}};
  const modern={'x-rtxfg-mfg171':'1'};
  const created=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',16,modern);
  assert.deepEqual(created.content.presets,c.presets);
  const path='/v1/recipes/'+created.id;
  const old=await f.call('GET',path,null,u.token,'test-ip',16);
  assert.equal(Object.hasOwn(old.content,'presets'),false);
  old.content.notes='Old-client description';
  await f.call('PUT',path,{revision:old.revision,content:old.content},u.token,'test-ip',16);
  const current=await f.call('GET',path,null,u.token,'test-ip',16,modern);
  assert.deepEqual(current.content.presets,c.presets);
});

test('discovery keeps global ranks through pagination, scopes and public labels',async t=>{
  const f=fixture(t);
  const caps=await f.call('GET','/v1/capabilities');
  assert.equal(caps.discover,1);
  assert.equal(caps.optiAccel,1);
  const read=(parameters='')=>f.call('GET','/v1/discover'+parameters);
  assert.equal((await read()).totals.recipes,0);
  f.db.prepare('INSERT INTO users VALUES(?,?,0,0)').run('owner','offline@example.invalid');
  const add=f.db.prepare('INSERT INTO recipes(id,author,game,content,updated,submission) VALUES(?,?,?,?,?,?)');
  for(let i=0;i<106;i++){
    const id='steam:'+(1000+i);
    const gpuModel=['RTX3070Ti','RTX 2060','NVIDIA GeForce GTX 1650','Intel Arc A750','Radeon RX 6800','generic device'][i%6];
    add.run(randomUUID(),'owner',id,JSON.stringify({...content(),gpuModel,game:{id,name:'Title '+i}}),1800000000-i,randomUUID());
  }
  const list=await read();
  assert.equal(list.nextOffset,100);
  assert.equal(list.items.length,100);
  assert.equal(list.matches,106);
  assert.equal(list.players[0].games,106);
  const second=await read('?offset=100');
  assert.deepEqual(second.items.map(i=>i.rank),[101,102,103,104,105,106]);
  assert.equal(second.nextOffset,null);
  assert.equal((await read('?q=Title%20105')).items[0].rank,106);
  assert.equal((await read('?q=missing')).items.length,0);
  assert.equal((await read('?game=steam:55555')).items.length,0);
  assert.deepEqual(list.graphics.map(g=>g.id).sort(),['GTX','Intel Arc','RTX 20','RTX 30','Radeon','other']);
  assert.equal(list.graphics.reduce((n,g)=>n+g.recipes,0),106);
  assert.ok(!JSON.stringify(list).includes('generic device'));
});

function fixture(t,extra={}) {
  const db=openStore(':memory:');t.after(()=>db.close());let clock=1800000000;const mail=[];
  const api=createApi(db,{secret:'unit-test-'.repeat(5),now:()=>clock,sendCode:async(email,code)=>mail.push({email,code}),adminEmail:'admin@example.com',...extra});
  const call=(method,path,body,token,ip='test-ip',feedback=false,extraHeaders={})=>api({method,url:new URL(path,'http://localhost'),body,headers:{...extraHeaders,...(token?{authorization:'Bearer '+token}:{}),...(feedback?{'x-rtxfg-feedback':feedback===true?'2':String(feedback)}:{})},ip});
  const login=async(email='player@example.com')=>{const c=await call('POST','/v1/auth/code',{email});const m=mail.at(-1);return call('POST','/v1/auth/verify',{challenge:c.challenge,code:m.code});};
  return {db,mail,call,login,api,tick:s=>{clock+=s;}};
}
const reject=(promise,code)=>assert.rejects(promise,e=>e.message===code);
test('a new device can log in again after a server restart and recover only its own profiles',async t=>{
  const dir=mkdtempSync(join(tmpdir(),'rtxfg-links-')), file=join(dir,'service.sqlite');
  let db, delivered;
  t.after(()=>{db?.close();rmSync(dir,{recursive:true,force:true});});
  const restart=()=>{
    db?.close();
    db=openStore(file);
    const api=createApi(db,{secret:'session-test-'.repeat(4),sendCode:async(_,code)=>{delivered=code;}});
    return (method,path,body,token)=>api({method,url:new URL(path,'http://localhost'),body,
      headers:{accept:'application/vnd.rtxfg.links-v1+json',...(token && {authorization:'Bearer '+token})}});
  };
  let call=restart();
  const login=async email=>{
    const {challenge}=await call('POST','/v1/auth/code',{email});
    return call('POST','/v1/auth/verify',{challenge,code:delivered});
  };
  const a=await login('user@example.com');
  const saved=await call('PUT','/v1/me/links',{user:a.user.id,revision:0,links:{douyin:'https://www.douyin.com/user/name'}},a.token);
  await call('POST','/v1/auth/logout',{},a.token);
  call=restart();
  await reject(call('GET','/v1/me/links',null,a.token),'session_expired');
  const b=await login('second@example.com');
  assert.deepEqual((await call('GET','/v1/me/profile',null,b.token)).linkedProfiles.links,{});
  const again=await login('USER@example.com');
  assert.notEqual(a.token,again.token);
  assert.equal(a.user.id,again.user.id);
  assert.deepEqual((await call('GET','/v1/me/profile',null,again.token)).linkedProfiles,saved);
  assert.deepEqual((await call('GET','/v1/recipes?game=steam:292030',null,again.token)).myProfiles,saved);
  assert.equal((await call('GET','/v1/recipes?game=steam:292030')).myProfiles,undefined);
  assert.equal(db.prepare('PRAGMA quick_check').get().quick_check,'ok');
});
test('P-series models survive sharing and editing with both earlier client formats',async t=>{
  const f=fixture(t),a=await f.login(), cards='application/vnd.rtxfg.cards-v2+json';
  const headers={accept:cards+', application/vnd.rtxfg.pascal-v1+json'};
  const models=['P102-100','P102-101','P104-100','P104-101','P106-090','P106-100'];
  for (const [i,model] of models.entries()){
    const draft={...content(),game:{id:'steam:'+(i+10),name:'Game'},gpuAlias:'NVIDIA '+model};
    const card=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:draft},a.token,'test-ip',16,headers);
    assert.equal(card.content.gpuAlias,draft.gpuAlias);
    const route='/v1/recipes/'+card.id;
    for(const legacy of [{},{accept:cards}]){
      const old=await f.call('GET',route,null,a.token,'test-ip',16,legacy);
      assert.equal(old.content.gpuAlias,'unknown');
      await f.call('PUT',route,{content:old.content,revision:old.revision},a.token,'test-ip',16,legacy);
      assert.equal((await f.call('GET',route,null,null,'test-ip',16,headers)).content.gpuAlias,draft.gpuAlias);
    }
  }
});
test('profile links follow the author across old and new cards without changing tutorials, votes or dates', async t=>{
  const f=fixture(t), a=await f.login(), b=await f.login('other@example.com');
  const h={'x-rtxfg-creator-links':'1',accept:'application/json, application/vnd.rtxfg.links-v1+json'};
  const read=(path,who,headers=h)=>f.call('GET',path,null,who?.token,'local',16,headers);
  const post=(who,links)=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:{...content(),links}},who.token,'local',16,h);
  const save=(who,revision,links,user=a.user.id)=>f.call('PUT','/v1/me/links',{user,revision,links},who?.token,'local',16,h);
  const author=a.user.id, path='/v1/me/links', profile='/v1/me/profile';
  assert.equal((await read('/v1/capabilities')).profileLinks,1);
  assert.deepEqual(await read(path,a),{user:author,revision:0,links:{}});
  await reject(read(path),'login_required');
  await reject(save(null,0,{}),'login_required');
  await reject(save(b,0,{}),'account_changed');
  await reject(save(a,0,{tutorial:'https://www.bilibili.com/video/BVxxx'}),'unsupported_field');
  await reject(save(a,-1,{}),'invalid_revision');
  for (const bilibili of ['https://space.bilibili.com.evil.test/1','http://space.bilibili.com/1',
    'https://www.douyin.com/user/x','https://me@space.bilibili.com/1','file:///home/x','https://b23.tv/test']) {
    await reject(save(a,0,{bilibili}),'invalid_creator_link');
  }
  const oldLinks={bilibili:'https://space.bilibili.com/1',tutorial:'https://www.bilibili.com/video/BV1234'};
  const before=await post(a,oldLinks), other=await post(b,oldLinks);
  const route='/v1/recipes/'+before.id, list='/v1/recipes?game=steam:292030';
  await f.call('PUT',route+'/vote',{revision:1,value:1},b.token,'local',16,h);
  assert.deepEqual((await read(list)).items[0].content.links,oldLinks);
  const links={bilibili:'https://space.bilibili.com/2',douyin:'https://www.douyin.com/user/abc',
    heybox:'https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=hey123'};
  const saved=await save(a,0,{...links,heybox:links.heybox+'&h_src=tracking',douyin:links.douyin+'?from=abc#frag'});
  assert.deepEqual(saved,{user:author,revision:1,links});
  assert.deepEqual(await save(a,0,links),saved);
  assert.deepEqual(await save(a,1,links),saved);
  await reject(save(a,0,{}),'links_changed');
  assert.deepEqual((await read(profile,a)).linkedProfiles,saved);
  assert.equal((await read(profile,a,{})).linkedProfiles,undefined);
  assert.deepEqual(await read(path,b),{user:b.user.id,revision:0,links:{}});
  assert.deepEqual((await read('/v1/recipes/'+other.id)).content.links,oldLinks);
  const after=await read(route,b);
  assert.deepEqual(after.content.links,{...links,tutorial:oldLinks.tutorial});
  assert.equal(after.updatedAt,before.updatedAt);
  assert.equal(after.revision,1);
  assert.equal(after.liked,true);
  assert.equal(after.linkedProfiles,undefined);
  assert.equal((await read(route,b,{})).content.links,undefined);
  const newCard=await post(a,{});
  assert.deepEqual(newCard.content.links,links);
  const only={bilibili:links.bilibili};
  assert.deepEqual((await save(a,1,only)).links,only);
  assert.deepEqual((await read('/v1/recipes/'+newCard.id)).content.links,only);
  assert.equal((await save(a,2,{})).revision,3);
  assert.deepEqual((await read(route)).content.links,{tutorial:oldLinks.tutorial});
  assert.equal((await read('/v1/recipes/'+newCard.id)).content.links,undefined);
  assert.deepEqual((await read(list)).items.find(c=>c.id===other.id).content.links,oldLinks);
});
test('profile avatars, vote, report, visibility and account changes never leak across a cached page',async t=>{
  const f=fixture(t), a=await f.login(), b=await f.login('other@example.com');
  const headers={accept:'application/vnd.rtxfg.cards-v2+json','x-rtxfg-author-name':'1'};
  const post=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},a.token);
  const path='/v1/recipes/'+post.id;
  const list=(u,filter='')=>f.call('GET','/v1/recipes?game=steam:292030'+filter,null,u?.token,'here',16,headers);
  await f.call('PUT',path+'/vote',{revision:1,value:-1},b.token,'here',16);
  await f.call('PUT',path+'/report',{reason:'error'},b.token,'here',16);
  await f.call('PUT','/v1/me/profile',{nickname:'River'},a.token);
  await f.call('PUT','/v1/me/avatar',{avatar:89},a.token);
  const changes=()=>f.db.prepare('SELECT total_changes() n').get().n;
  const start=changes();
  for(const who of [b,a,undefined,b]){
    const {items:[row]}=await list(who);
    assert.deepEqual([row.mine,row.disliked,row.reported,row.avatar,row.content.authorName],[who===a,who===b,who===b,89,'River']);
  }
  assert.equal((await list(a,'&reported=1')).items.length,0);
  assert.equal((await list(b,'&mine=1')).items.length,0);
  assert.equal(changes(),start);
  f.db.prepare("UPDATE recipes SET status='hidden' WHERE id=?").run(post.id);
  assert.equal((await list()).total,0);
  assert.equal((await list(a,'&mine=1')).total,1);
  assert.equal((await list(b,'&reported=1')).total,1);
  await reject(list(null,'&mine=1'),'login_required');
  await reject(list(null,'&sort=constructor'),'invalid_sort');
  f.db.prepare("UPDATE users SET blocked=1 WHERE id=?").run(a.user.id);
  assert.equal((await list(b,'&reported=1')).items.length,0);
});
test('only explicit 0 disables the site-wide mail limit',()=>{
  assert.equal(configuredMailLimit(),100);
  assert.equal(configuredMailLimit(''),100);
  assert.equal(configuredMailLimit('0'),0);
  assert.equal(configuredMailLimit('150'),150);
  for (const x of ['-1','00',' ','0.0','1.5','10001','invalid']) {
    assert.throws(()=>configuredMailLimit(x),/invalid_mail_limit/);
  }
});
test('a full day can continue without resetting counts or bypassing email, IP and resend limits',async t=>{
  const f=fixture(t,{dailyMailLimit:0,mailHealth:()=>({ok:true,state:'ready'})});
  const start=1800000000, day=Math.floor(start/86400)*86400;
  f.db.prepare("INSERT INTO limits VALUES('mail-total',?,100)").run(day);
  const admin=await f.login('admin@example.com');
  const view=()=>f.call('GET','/v1/admin/mail-health',null,admin.token);
  assert.deepEqual((await view()).quota,{used:101,limit:0,resetAt:day+86400});
  assert.deepEqual(await f.call('GET','/v1/health/mail'),{ok:true});
  const normal=await f.login();
  await reject(f.call('GET','/v1/admin/mail-health',null,normal.token),'admin_required');
  const send=(email,ip)=>f.call('POST','/v1/auth/code',{email},null,ip);
  await send('repeat@example.com','first');
  await reject(send('repeat@example.com','another'),'wait_before_resending');
  for(let j=1;j<5;j++){f.tick(61);await send('repeat@example.com','ip'+j);}
  f.tick(61);await reject(send('repeat@example.com','other'),'rate_limited');
  for(let j=0;j<10;j++)await send('u'+j+'@example.com','same-ip');
  await reject(send('next@example.com','same-ip'),'rate_limited');
  assert.equal((await view()).quota.used,117);
  assert.equal(f.mail.length,17);
  assert.equal(mailUsage(f.db,0,day+86400).used,0);
});
test('an SMTP backlog is bounded and rejected requests do not consume delivery quota',async t=>{
  const {promise,resolve}=Promise.withResolvers();
  const f=fixture(t,{sendCode:()=>promise,dailyMailLimit:7});
  const send=n=>f.call('POST','/v1/auth/code',{email:'test'+n+'@example.com'},null,'ip'+n);
  const first=send(0);
  await reject(send(0),'wait_before_resending');
  const queued=[1,2,3,4,5].map(send);
  await reject(send(6),'mail_busy');
  assert.equal((await f.call('GET','/v1/health')).ok,true);
  assert.equal(f.db.prepare("SELECT count FROM limits WHERE key='mail-total'").get().count,6);
  resolve();
  await Promise.all([first,...queued]);
  await send(6);
  await reject(send(7),'rate_limited');
  assert.equal(f.db.prepare("SELECT count(*) n FROM codes").get().n,7);
});
test('Historical dates are recovered only when the first revision is still present',t=>{
  const dir=mkdtempSync(join(tmpdir(),'rtxfg-dates-'));t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const file=join(dir,'test.sqlite');let db=openStore(file);
  db.exec("INSERT INTO users VALUES('author','a@example.com',0,1)");
  for(const revision of [1,2])db.prepare('INSERT INTO recipes(id,author,game,revision,content,updated,submission) VALUES(?,?,?,?,?,?,?)').run(String(revision),'author','steam:292030',revision,JSON.stringify(content()),100,String(revision));
  db.exec('ALTER TABLE recipes DROP COLUMN created; PRAGMA user_version=4;');db.close();db=openStore(file);
  assert.equal(db.prepare("SELECT created FROM recipes WHERE id='1'").get().created,100);
  assert.equal(db.prepare("SELECT created FROM recipes WHERE id='2'").get().created,null);db.close();
});
test('Publication dates survive edits and remain opt-in for older clients',async t=>{
  const f=fixture(t),a=await f.login();
  const r=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},a.token,'test-ip',5);
  assert.equal(r.createdAt,r.updatedAt);f.tick(86400);
  const edit=await f.call('PUT','/v1/recipes/'+r.id,{revision:1,content:{...content(),notes:'Edited'}},a.token,'test-ip',5);
  assert.equal(edit.createdAt,r.createdAt);assert.ok(edit.updatedAt>edit.createdAt);
  for(const feedback of [false,2,3,4])assert.equal(Object.hasOwn(await f.call('GET','/v1/recipes/'+r.id,null,a.token,'test-ip',feedback),'createdAt'),false);
});
test('Like counts determine global pagination regardless of dislikes and hardware',async t=>{
  const f=fixture(t),a=await f.login(),b=await f.login('b@example.com'),c=await f.login('c@example.com'),d=await f.login('d@example.com');
  const high=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},a.token);
  const low=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},a.token);
  for(const user of [b,c])await f.call('PUT','/v1/recipes/'+high.id+'/vote',{revision:1,value:1},user.token);
  await f.call('PUT','/v1/recipes/'+high.id+'/vote',{revision:1,value:-1},d.token);
  await f.call('PUT','/v1/recipes/'+low.id+'/vote',{revision:1,value:1},b.token);
  // Give the tied net-score card a later update; likes still take priority.
  f.tick(1);await f.call('PUT','/v1/recipes/'+low.id,{revision:1,content:content()},a.token);
  assert.deepEqual((await f.call('GET','/v1/recipes?game=steam:292030',null,null,'test-ip',5)).items.map(v=>v.id),[high.id,low.id]);
});
test('OTP is one-use, bound to challenge, expires, and five wrong attempts persist',async t=>{
  const f=fixture(t);const c=await f.call('POST','/v1/auth/code',{email:'A@EXAMPLE.COM'}),code=f.mail[0].code;
  assert.equal(f.mail[0].email,'a@example.com');assert.ok(!JSON.stringify(f.db.prepare('SELECT * FROM codes').get()).includes(code));
  for(let i=0;i<5;i++)await reject(f.call('POST','/v1/auth/verify',{challenge:c.challenge,code:code==='000000'?'111111':'000000'}),'invalid_or_expired_code');
  await reject(f.call('POST','/v1/auth/verify',{challenge:c.challenge,code}),'invalid_or_expired_code');
  f.tick(61);const d=await f.call('POST','/v1/auth/code',{email:'a@example.com'});
  const good=await f.call('POST','/v1/auth/verify',{challenge:d.challenge,code:f.mail.at(-1).code});assert.equal(good.token.length,43);
  await reject(f.call('POST','/v1/auth/verify',{challenge:d.challenge,code:f.mail.at(-1).code}),'invalid_or_expired_code');
  await f.call('POST','/v1/auth/logout',{},good.token);await reject(f.call('GET','/v1/me',null,good.token),'session_expired');
  const e=await f.call('POST','/v1/auth/code',{email:'b@example.com'});f.tick(601);await reject(f.call('POST','/v1/auth/verify',{challenge:e.challenge,code:f.mail.at(-1).code}),'invalid_or_expired_code');
});
test('Mail failure revokes code and quotas bound concurrent delivery',async t=>{
  const f=fixture(t,{sendCode:async()=>{throw Error('SMTP credential must not escape');}});
  await reject(f.call('POST','/v1/auth/code',{email:'a@example.com'}),'mail_unavailable');assert.equal(f.db.prepare('SELECT COUNT(*) n FROM codes').get().n,0);
  const g=fixture(t);const results=await Promise.allSettled(Array.from({length:3},()=>g.call('POST','/v1/auth/code',{email:'b@example.com'})));
  assert.equal(results.filter(v=>v.status==='fulfilled').length,1);assert.equal(g.mail.length,1);
});
test('Anonymous browse, strict game isolation, owner controls, five-item cap and idempotency',async t=>{
  const f=fixture(t),a=await f.login(),b=await f.login('b@example.com');const submission=randomUUID();
  const r=await f.call('POST','/v1/recipes',{submission,content:content()},a.token);
  assert.equal((await f.call('POST','/v1/recipes',{submission,content:content()},a.token)).id,r.id);
  await reject(f.call('POST','/v1/recipes',{submission,content:{...content(),title:'不同'}},a.token),'submission_conflict');
  assert.equal((await f.call('GET','/v1/recipes?game=steam:292030')).total,1);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:100')).total,0);
  assert.ok(!JSON.stringify(await f.call('GET','/v1/recipes?game=steam:292030')).includes('example.com'));
  await reject(f.call('DELETE','/v1/recipes/'+r.id,{revision:1},b.token),'not_owner');
  const creates=await Promise.allSettled(Array.from({length:5},()=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},a.token)));
  assert.equal(creates.filter(v=>v.status==='fulfilled').length,4);
  await f.call('DELETE','/v1/recipes/'+r.id,{revision:1},a.token);
  await reject(f.call('GET','/v1/recipes/'+r.id),'not_found');
  await f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},a.token);
});
test('Likes are unique and reversible, survive edits; hidden content stays hidden after edits',async t=>{
  const f=fixture(t),a=await f.login(),b=await f.login('b@example.com'),admin=await f.login('admin@example.com');
  const r=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},a.token),path='/v1/recipes/'+r.id;
  await reject(f.call('PUT',path+'/like',{revision:1,liked:true},a.token),'own_recipe_like');
  for(let i=0;i<2;i++)assert.equal((await f.call('PUT',path+'/like',{revision:1,liked:true},b.token)).likes,1);
  assert.equal((await f.call('PUT',path+'/like',{revision:1,liked:false},b.token)).likes,0);
  await f.call('PUT',path+'/like',{revision:1,liked:true},b.token);
  const next=await f.call('PUT',path,{revision:1,content:{...content(),notes:'新修订'}},a.token);assert.equal(next.likes,1);assert.equal(next.revision,2);
  await reject(f.call('PUT',path+'/like',{revision:1,liked:true},b.token),'revision_changed');
  await f.call('PUT',path+'/report',{reason:'需要核实'},b.token);
  await reject(f.call('POST','/v1/admin/moderate',{id:r.id,action:'hide'},b.token),'admin_required');
  await f.call('POST','/v1/admin/moderate',{id:r.id,action:'hide'},admin.token);
  await f.call('PUT',path,{revision:2,content:content()},a.token);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:292030')).total,0);
  await f.call('POST','/v1/admin/moderate',{id:r.id,action:'restore'},admin.token);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:292030')).total,1);
  await f.call('POST','/v1/admin/moderate',{id:r.id,action:'block_author'},admin.token);
  await reject(f.call('GET','/v1/me',null,a.token),'session_expired');
  assert.equal((await f.call('GET','/v1/recipes?game=steam:292030')).total,0);
});
test('Public contract rejects paths, injected fields, schemes and loader combinations',()=>{
  for(const mutate of [c=>c.path='C:\\Users\\person',c=>c.notes='C:\\Users\\person',c=>c.entries=['../../hack.dll'],c=>c.scheme='native-0.2.6-stable',c=>c.entries=['dxgi.dll','rtx-encore.asi'],c=>c.game.id='steam:0',c=>c.gpuAlias='whatever',c=>c.notes='<script>x</script>']){
    const c=content();mutate(c);assert.throws(()=>recipe(c));
  }
  const c=content();c.game={id:'custom:'+digest('my game'),name:'My Game'};assert.equal(recipe(c).game.id,c.game.id);
});

test('Feedback is exclusive, reversible, retained across edits and legacy-compatible',async t=>{
  const f=fixture(t),a=await f.login(),b=await f.login('b@example.com');
  const r=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},a.token),path='/v1/recipes/'+r.id;
  assert.equal(Object.hasOwn(r,'dislikes'),false);
  const vote=value=>f.call('PUT',path+'/vote',{revision:1,value},b.token,'test-ip',true);
  await f.call('PUT',path+'/like',{revision:1,liked:true},b.token);
  let c=await vote(-1);assert.equal(c.likes,0);assert.equal(c.dislikes,1);assert.equal(c.disliked,true);
  c=await vote(-1);assert.equal(c.dislikes,1);
  c=await vote(1);assert.equal(c.likes,1);assert.equal(c.dislikes,0);assert.equal(c.liked,true);
  c=await vote(0);assert.equal(c.likes+c.dislikes,0);
  await reject(f.call('PUT',path+'/vote',{revision:1,value:-1},a.token),'own_recipe_like');
  await reject(vote(2),'invalid_vote');
  await vote(-1);
  c=await f.call('PUT',path,{revision:1,content:{...content(),notes:'新版本'}},a.token,'test-ip',true);
  assert.equal(c.dislikes,1);assert.equal(c.revision,2);
  await reject(vote(1),'revision_changed');
  c=await f.call('PUT',path+'/vote',{revision:2,value:1},b.token,'test-ip',true);
  assert.equal(c.likes,1);assert.equal(c.dislikes,0);
  const legacy=await f.call('GET',path,null,b.token);assert.equal(Object.hasOwn(legacy,'disliked'),false);
  assert.equal(f.db.prepare('PRAGMA user_version').get().user_version,5);
});

test('Owners edit an existing full-quota share without duplication and may delete only their own',async t=>{
  const f=fixture(t),owner=await f.login(),other=await f.login('other@example.com');
  const cards=[];
  for(let i=0;i<5;i++)cards.push(await f.call('POST','/v1/recipes',{submission:randomUUID(),content:{...content(),title:'方案 '+i}},owner.token));
  const original=cards[0],path='/v1/recipes/'+original.id;
  const edited={...original.content,title:'修正后的方案',notes:'重新测试后的说明',entries:['version.dll'],gpuAlias:'rtx4060'};
  await reject(f.call('PUT',path,{revision:1,content:edited},other.token),'not_owner');
  await reject(f.call('PUT',path,{revision:1,content:{...edited,game:{id:'steam:100',name:'其他游戏'}}},owner.token),'game_cannot_change');
  const updated=await f.call('PUT',path,{revision:1,content:edited},owner.token);
  assert.equal(updated.id,original.id);assert.deepEqual(updated.content,edited);assert.equal(updated.revision,2);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:292030&mine=1',null,owner.token)).total,5);
  await reject(f.call('PUT',path,{revision:1,content:edited},owner.token),'revision_changed');
  await reject(f.call('DELETE',path,{revision:2},other.token),'not_owner');
  await reject(f.call('DELETE',path,{revision:1},owner.token),'revision_changed');
  await f.call('DELETE',path,{revision:2},owner.token);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:292030&mine=1',null,owner.token)).total,4);
});

test('Admin lists all, searches, reviews possible duplicates and deletes with conflict checks',async t=>{
  const f=fixture(t),a=await f.login(),b=await f.login('b@example.com'),admin=await f.login('admin@example.com');
  const create=c=>f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},a.token);
  const first=await create(content()),second=await create({...content(),title:'同方案不同备注',notes:'需要比较'});
  await create({...content(),renderer:'vulkan',title:'另一接口'});
  await reject(f.call('GET','/v1/admin/recipes',null,b.token),'admin_required');
  assert.equal((await f.call('GET','/v1/admin/recipes',null,admin.token)).total,3);
  assert.equal((await f.call('GET','/v1/admin/recipes?filter=duplicates',null,admin.token)).total,2);
  assert.equal((await f.call('GET','/v1/admin/recipes?q='+encodeURIComponent('另一接口'),null,admin.token)).total,1);
  await f.call('PUT','/v1/recipes/'+first.id+'/vote',{revision:1,value:-1},b.token);
  await f.call('PUT','/v1/recipes/'+first.id+'/report',{reason:'核实'},b.token);
  assert.equal((await f.call('GET','/v1/admin/recipes?filter=reported',null,admin.token)).total,1);
  await reject(f.call('POST','/v1/admin/moderate',{id:first.id,action:'delete',revision:99},admin.token),'revision_changed');
  await f.call('POST','/v1/admin/moderate',{id:first.id,action:'delete',revision:1},admin.token);
  await reject(f.call('GET','/v1/recipes/'+first.id),'not_found');
  assert.equal(f.db.prepare('SELECT content FROM recipes WHERE id=?').get(first.id).content,'{}');
  assert.equal(f.db.prepare('SELECT COUNT(*) n FROM dislikes').get().n,0);
  assert.equal(f.db.prepare('SELECT COUNT(*) n FROM reports').get().n,0);
  assert.equal(f.db.prepare("SELECT COUNT(*) n FROM audit WHERE action='delete'").get().n,1);
  assert.equal((await f.call('GET','/v1/admin/recipes?filter=duplicates',null,admin.token)).total,0);
  assert.equal((await f.call('GET','/v1/recipes/'+second.id)).id,second.id);
});

test('Version-one database upgrade preserves accounts, recipes and positive feedback',t=>{
  const dir=mkdtempSync(join(tmpdir(),'rtxfg-migration-'));t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const file=join(dir,'test.sqlite');let db=openStore(file);
  db.exec("INSERT INTO users VALUES('author','a@example.com',0,1),('reader','r@example.com',0,1)");
  db.prepare('INSERT INTO recipes(id,author,game,content,updated,submission) VALUES(?,?,?,?,?,?)').run('recipe','author','steam:292030',JSON.stringify(content()),1,'submission');
  db.exec("INSERT INTO likes VALUES('recipe',1,'reader'); DROP TABLE dislikes; DROP TABLE game_keys; DROP TABLE game_mapping_changes; ALTER TABLE reports DROP COLUMN active; ALTER TABLE reports DROP COLUMN reviewed_revision; ALTER TABLE recipes DROP COLUMN created; PRAGMA user_version=1;");db.close();
  db=openStore(file);assert.equal(db.prepare('SELECT COUNT(*) n FROM likes').get().n,1);assert.equal(db.prepare('SELECT COUNT(*) n FROM users').get().n,2);db.close();
  db=openStore(file);assert.equal(db.prepare('SELECT COUNT(*) n FROM recipes').get().n,1);assert.equal(db.prepare('SELECT COUNT(*) n FROM dislikes').get().n,0);db.close();
});
test('4.3.47 can publish and edit through a forwarding proxy', async t => {
  const f = fixture(t), user = await f.login();
  const server = httpServer(f.api, {origin:'https://recommend.example.com', trustProxy:true});
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => server.close(resolve)));
  const base = 'http://127.0.0.1:' + server.address().port + '/v1/recipes';
  const features = ['delta041','delta6','mfg171','mfg172','creator-links','author-name','encore240',
    'encore250','pipo042','native-streamline','yanyun-nr','recipe-installs','anr','optiscaler-nr','optiscaler-sl'];
  const headers = {
    ...Object.fromEntries(features.map(name => ['x-rtxfg-' + name, '1'])),
    'x-rtxfg-feedback':'16', 'user-agent':'RTXFG/4.3.47', accept:'application/json', 'cache-control':'no-cache',
    'content-type':'application/json', 'x-real-ip':'127.0.0.1', 'x-forwarded-for':'127.0.0.1',
    'x-forwarded-proto':'https', 'x-forwarded-host':'recommend.example.com', 'x-forwarded-port':'443',
    'x-request-id':randomUUID(), via:'1.1 edge', 'accept-language':'zh-CN', authorization:'Bearer ' + user.token,
  };
  const share = {submission:randomUUID(), content:content()};
  const post = async (url, method, body) => {
    const response = await fetch(url, {method, headers, body:JSON.stringify(body)});
    assert.equal(response.status, 200);
    assert.match(response.headers.get('content-type'), /^application\/json/);
    return response.json();
  };
  const posted = await post(base, 'POST', share);
  assert.equal((await post(base, 'POST', share)).id, posted.id);
  const edited = await post(base + '/' + posted.id, 'PUT',
    {revision:posted.revision, content:{...share.content, notes:'Updated after restart'}});
  assert.equal(edited.content.notes, 'Updated after restart');
  assert.equal(f.db.prepare('SELECT COUNT(*) AS n FROM recipes').get().n, 1);
});

test('HTTP rejects oversized bodies and foreign origins, does not leak backend errors',async t=>{
  const f=fixture(t),server=httpServer(f.call?async args=>{if(args.url.pathname==='/v1/fail')throw Error('secret');return {ok:true};}:null,{origin:'https://recommend.example.com'});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));t.after(()=>server.close());const base='http://127.0.0.1:'+server.address().port;
  assert.equal((await fetch(base+'/v1/health',{headers:{Origin:'https://evil.example'}})).status,403);
  assert.equal((await fetch(base+'/v1/x',{method:'POST',headers:{'Content-Type':'application/json'},body:'x'.repeat(65537)})).status,413);
  assert.deepEqual(await (await fetch(base+'/v1/fail')).json(),{error:'internal_error'});
});

test('early editors can change notes without losing stock 0.4.3 presets',async t=>{
  const f=fixture(t), user=await f.login();
  const presets={schema:1,profile:'upstream043',values:{rr_mode:'Mixed'},defaults:{rr_mode:'Off'}};
  const setup={...content(),scheme:'upstream-0.3.5-310-9',patchVersion:'0.4.3',entries:['version.dll'],presets};
  const saved=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:setup},user.token,'ip',16);
  const path='/v1/recipes/'+saved.id;
  for(const protocol of [6,7,8]){
    const old=await f.call('GET',path,null,user.token,'ip',protocol);
    assert.equal(old.content.presets,undefined);
    await f.call('PUT',path,{revision:old.revision,content:{...old.content,notes:'Edited '+protocol}},user.token,'ip',protocol);
    const current=await f.call('GET',path,null,user.token,'ip',16);
    assert.equal(current.content.notes,'Edited '+protocol);
    assert.deepEqual(current.content.presets,presets);
  }
});

test('the next cursor always fits the requesting client at the legacy page limit',async t=>{
  const f=fixture(t);
  const users=f.db.prepare('INSERT INTO users(id,email,created) VALUES(?,?,?)');
  const cards=f.db.prepare('INSERT INTO recipes(id,author,game,content,updated,submission,created) VALUES(?,?,?,?,?,?,?)');
  const draft=content(), text=JSON.stringify(draft);
  f.db.exec('BEGIN');
  for(let i=0;i<10010;i++){
    const owner=randomUUID(), at=1700000000+i;
    users.run(owner,'member'+i+'@example.com',at);
    cards.run(randomUUID(),owner,draft.game.id,text,at,randomUUID(),at);
  }
  f.db.exec('COMMIT');
  const list=(offset,extended)=>f.call('GET','/v1/recipes?game=steam:292030&offset='+offset,null,null,'ip',16,
    extended?{accept:'application/vnd.rtxfg.long-feed+json'}:{});
  for(const extended of [true,false,true]){
    const page=await list(9984,extended);
    assert.equal(page.items.length,24);
    assert.equal(page.nextOffset,extended?10008:null);
    if(extended){
      const tail=await list(page.nextOffset,true);
      assert.equal(tail.items.length,2);
      assert.equal(tail.nextOffset,null);
    }
  }
  await assert.rejects(list(10008,false),/invalid_page/);
});

test('only active reporters contribute to admin counts and report reasons',async t=>{
  const f=fixture(t), owner=await f.login(), admin=await f.login('admin@example.com');
  const a=await f.login('a@example.com'), b=await f.login('b@example.com');
  const post=user=>f.call('POST','/v1/recipes',{content:content(),submission:randomUUID()},user.token);
  const card=await post(owner), second=await post(a);
  const path='/v1/recipes/'+card.id+'/report';
  await f.call('PUT',path,{reason:'excluded'},a.token,'ip',16);
  await f.call('PUT',path,{reason:'visible'},b.token,'ip',16);
  await f.call('POST','/v1/admin/moderate',{id:second.id,action:'block_author',revision:1},admin.token);
  for(const endpoint of ['/v1/admin/reports','/v1/admin/recipes?filter=reported']){
    const {reports,reasons}=(await f.call('GET',endpoint,null,admin.token,'ip',16)).items[0];
    assert.equal(reports,1);
    assert.deepEqual(reasons,['visible']);
  }
});

test('Reports are distinct, reversible, hide at three and remain reviewable after withdrawal',async t=>{
  const f=fixture(t),owner=await f.login(),admin=await f.login('admin@example.com'),readers=[];
  for(let i=0;i<3;i++)readers.push(await f.login(`reader${i}@example.com`));
  const r=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:content()},owner.token),path='/v1/recipes/'+r.id;
  const report=(who,method='PUT')=>f.call(method,path+'/report',method==='PUT'?{reason:'误导信息'}:{},who.token,'test-ip',3);
  await reject(report(owner),'own_recipe_report');
  for(let i=0;i<3;i++)assert.equal((await report(readers[0])).status,'visible');
  assert.equal(f.db.prepare('SELECT COUNT(*) n FROM reports WHERE active=1').get().n,1);
  assert.equal((await report(readers[0],'DELETE')).reported,false);
  await report(readers[0]);await report(readers[1]);
  const hidden=await report(readers[2]);assert.equal(hidden.status,'hidden');assert.equal(hidden.reported,true);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:292030')).total,0);
  assert.equal((await f.call('GET','/v1/recipes?game=steam:292030&reported=1',null,readers[0].token,'test-ip',3)).items[0].reported,true);
  await reject(f.call('GET','/v1/recipes?game=steam:292030&reported=1'),'login_required');
  await report(readers[2],'DELETE');assert.equal(f.db.prepare('SELECT status FROM recipes WHERE id=?').get(r.id).status,'hidden');
  await f.call('POST','/v1/admin/moderate',{id:r.id,action:'restore',revision:1},admin.token);
  await reject(report(readers[2]),'report_reviewed');
  await report(readers[0],'DELETE');await reject(report(readers[0]),'report_reviewed');
  assert.equal((await f.call('GET','/v1/admin/recipes?filter=reported',null,admin.token)).total,0);
  assert.equal(Object.hasOwn(await f.call('GET',path,null,readers[0].token,'test-ip',true),'reported'),false);
  await f.call('PUT',path,{revision:1,content:{...content(),notes:'新修订'}},owner.token);
  assert.equal((await report(readers[0])).status,'visible');
  assert.equal(f.db.prepare("SELECT COUNT(*) n FROM audit WHERE action='report_threshold_hide'").get().n,1);
});

test('Mail health hides details publicly and does not test SMTP on read',async t=>{
  let ready=false;
  const f=fixture(t,{mailHealth:()=>({ok:ready,state:ready?'ready':'smtp_unavailable',checkedAt:1000,lastAcceptedAt:500})});
  await reject(f.call('GET','/v1/health/mail'),'mail_unavailable');
  assert.equal((await f.call('GET','/v1/health')).ok,true);
  ready=true;assert.deepEqual(await f.call('GET','/v1/health/mail'),{ok:true});
  await reject(f.call('GET','/v1/admin/mail-health'),'admin_required');
  const admin=await f.login('admin@example.com');assert.equal((await f.call('GET','/v1/admin/mail-health',null,admin.token)).checkedAt,1000);
});


test('dlssg 0.4.1 profiles are versioned and hidden from older clients without losing edits',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...content(),scheme:'upstream-0.3.5-310-9',patchVersion:'0.4.1',entries:['version.dll'],presets:{schema:1,profile:'upstream041',values:{fg_engine:'XeSS',xess_hudless:'Auto',max_generated_frames:'3'},defaults:{fg_engine:'DLSS',xess_hudless:'Auto',max_generated_frames:'3'}}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',9);
  assert.equal(posted.content.presets.profile,'upstream041');
  const path='/v1/recipes/'+posted.id;
  for(const protocol of [false,5,6,7,8])assert.equal(Object.hasOwn((await f.call('GET',path,null,u.token,'test-ip',protocol)).content,'presets'),false);
  const old=await f.call('GET',path,null,u.token,'test-ip',8);old.content.notes='Old client keeps unseen parameters';
  await f.call('PUT',path,{revision:1,content:old.content},u.token,'test-ip',8);
  assert.deepEqual((await f.call('GET',path,null,u.token,'test-ip',9)).content.presets,posted.content.presets);
  const bad=structuredClone(c);bad.presets.values.max_generated_frames='5';assert.throws(()=>recipe(bad));
  bad.presets.values.max_generated_frames='3';bad.presets.values.sr_mode='On';bad.presets.defaults.sr_mode='Off';assert.throws(()=>recipe(bad));
  assert.throws(()=>recipe({...c,patchVersion:'0.4.0'}));
  assert.throws(()=>recipe({...c,presets:{...c.presets,profile:'upstream040'}}));
  assert.equal((await f.call('GET','/v1/capabilities')).dlssg041,1);
});

test('Encore 2.2 NIS and Auto settings are versioned and hidden from legacy readers without erasing shares',async t=>{
  const f=fixture(t),u=await f.login();
  const c={...shared(),patchVersion:'2.2.0',presets:{schema:1,profile:'rtx_encore_json_v4',values:{dlssWithoutGameDlss:'1',dlssWithoutGameDlssEngine:'nis',spatialAa:'smaa',overrideAutoFrameGeneration:'0'},defaults:{dlssWithoutGameDlss:'0',dlssWithoutGameDlssEngine:'dlss',spatialAa:'off',overrideAutoFrameGeneration:'1'}}};
  const posted=await f.call('POST','/v1/recipes',{submission:randomUUID(),content:c},u.token,'test-ip',15);
  assert.deepEqual(posted.content.presets,c.presets);
  let revision=posted.revision;
  for(const protocol of [12,13,14]) {
    const path='/v1/recipes/'+posted.id;
    const old=await f.call('GET',path,null,u.token,'test-ip',protocol);
    assert.equal(old.content.presets,undefined);
    old.content.notes='Legacy edit '+protocol;
    await f.call('PUT',path,{revision:revision++,content:old.content},u.token,'test-ip',protocol);
    assert.deepEqual((await f.call('GET',path,null,u.token,'test-ip',15)).content.presets,c.presets);
  }
  assert.throws(()=>recipe({...c,patchVersion:'2.1.0'}));
  assert.equal((await f.call('GET','/v1/capabilities')).encore220,1);
});

test('installation receipts are anonymous and idempotent and old clients keep their response shape', async t => {
  const f = fixture(t), owner = await f.login();
  const headers = {'x-rtxfg-recipe-installs':'1'};
  const create = title => f.call('POST', '/v1/recipes', {submission:randomUUID(), content:{...content(), title}}, owner.token);
  const first = await create('First');
  f.tick(3600);
  const second = await create('Second');
  const path = '/v1/recipes/'+first.id;
  const guest = (route, extra=headers) => f.call('GET', route, null, undefined, 'visitor', 16, extra);
  const list = sort => guest('/v1/recipes?game=steam:292030&sort='+sort);
  const report = operation => f.call('POST', path+'/installs', {operation});
  assert.equal((await guest('/v1/capabilities')).recipeInstalls,1);
  assert.equal((await guest(path)).downloads,0);
  assert.equal(Object.hasOwn(await guest(path,{}),'downloads'),false);
  const operation = randomUUID();
  await Promise.all([report(operation),report(operation)]);
  assert.equal((await guest(path)).downloads,1);
  await report(randomUUID());
  const counted = await guest(path);
  assert.equal(counted.downloads,2);
  assert.equal(counted.updatedAt,second.updatedAt-3600);
  assert.equal(counted.likes,0);
  assert.equal((await list('downloads')).items[0].id,first.id);
  assert.equal((await list('updated')).items[0].id,second.id);
  assert.equal((await list('likes')).items[0].id,second.id);
  await reject(list('unknown'),'invalid_sort');
  await reject(report('invalid'),'invalid_operation');
  await f.call('PUT',path,{revision:1,content:{...content(),title:'First revised'}},owner.token);
  assert.equal((await guest(path)).downloads,2);
  await f.call('DELETE',path,{revision:2},owner.token);
  await reject(report(randomUUID()),'install_target_gone');
});
