import {test} from 'node:test';
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {createApi} from '../src/api.mjs';
import {openStore} from '../src/store.mjs';

test('only the author can import unambiguous, still public per-card homepages before the first binding',async t=>{
  const db=openStore(':memory:');
  t.after(()=>db.close());
  let otp;
  const api=createApi(db,{secret:randomUUID(),sendCode:async(_,code)=>{otp=code;}});
  const path='/v1/me/links';
  const request=(method,route,body,token)=>api({url:new URL(route,'http://localhost'),method,body,
    headers:token ? {authorization:'Bearer '+token} : {}});
  const login=async email=>{
    const {challenge}=await request('POST','/v1/auth/code',{email});
    return request('POST','/v1/auth/verify',{challenge,code:otp});
  };
  const a=await login('author@example.invalid'),b=await login('viewer@example.invalid');
  const add=(who,links,state='visible')=>db.prepare(
    'INSERT INTO recipes(id,author,game,content,updated,submission,status) VALUES(?,?,?,?,?,?,?)')
    .run(randomUUID(),who.user.id,'steam:123',JSON.stringify({game:{name:'Test'},links}),11111111,randomUUID(),state);
  const bill='https://space.bilibili.com/123';
  add(a,{bilibili:bill,tutorial:'https://videos.example.org/tutorial'});
  add(a,{bilibili:bill+'?track=ignored',douyin:'https://www.douyin.com/user/x'});
  add(a,{douyin:'https://www.douyin.com/user/y'});
  add(a,{heybox:'https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=no'},'hidden');
  add(a,{heybox:'https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=deleted'},'deleted');
  add(b,{heybox:'https://www.xiaoheihe.cn/bbs/user_profile_share?user_id=other'});
  const read=who=>request('GET',path+'?history=1',null,who?.token);
  await assert.rejects(read(),/login_required/);
  const empty={user:a.user.id,revision:0,links:{}};
  assert.deepEqual(await request('GET',path,null,a.token),empty);
  assert.deepEqual(await read(a),{...empty,suggestions:{bilibili:bill}});
  assert.equal((await read(b)).suggestions.bilibili,undefined);
  assert.equal(db.prepare('SELECT COUNT(*) n FROM user_links').get().n,0);
  const saved=await request('PUT',path,{...empty,links:{bilibili:bill}},a.token);
  assert.deepEqual(await read(a),saved);
  const cleared=await request('PUT',path,{...saved,links:{}},a.token);
  assert.equal(cleared.revision,2);
  assert.deepEqual(await read(a),cleared);
});
