import {test} from 'node:test';
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {authService} from '../src/auth.mjs';
import {mailHealth} from '../src/mail-health.mjs';
import {mailQueue,serviceMailPolicy} from '../src/mail-queue.mjs';
import {createApi} from '../src/api.mjs';
import {cleanExpired,openStore} from '../src/store.mjs';
import {admission,networkKey} from '../src/admission.mjs';
import {httpServer} from '../src/http.mjs';

function isolated(t,sendCode,policy=serviceMailPolicy({})) {
  const db=openStore(':memory:');
  t.after(()=>db.close());
  let clock=1800000000;
  const api=createApi(db,{...policy,secret:'isolated test'.repeat(3),sendCode,now:()=>clock,
    dailyMailLimit:0,mailHealth:()=>({ok:true})});
  const call=(path,body,ip='office')=>api({url:new URL('/v1/'+path,'http://localhost'),method:body?'POST':'GET',body,ip});
  const send=(email,ip)=>call('auth/code',{email},ip);
  const verify=(challenge,code,ip)=>call('auth/verify',{challenge,code},ip);
  return {db,api,send,verify,call,step:n=>{clock+=n;},used:()=>db.prepare("SELECT count FROM limits WHERE key='mail-total'").get()?.count || 0};
}

test('mail health HTTP transitions distinguish a failing provider from the API without leaking details',async t=>{
  const events=[],db=openStore(':memory:');
  let available=true,clock=500,checks=0,budget=true;
  const health=mailHealth({now:()=>clock,quota:()=>budget,log:e=>events.push(e),
    verify:async()=>{checks++;if(!available)throw Object.assign(Error('private@example.invalid'),{code:'ETIMEDOUT'});},
    sendCode:()=>assert.fail('polling never sends mail')});
  const api=createApi(db,{secret:'isolated local'.repeat(4),mailHealth:health.status,sendCode:health.sendCode});
  const server=httpServer(api);
  await new Promise(r=>server.listen(0,'127.0.0.1',r));
  t.after(async()=>{await new Promise(r=>server.close(r));db.close();});
  const poll=async (code,path='health/mail')=>{
    const response=await fetch('http://127.0.0.1:'+server.address().port+'/v1/'+path);
    assert.equal(response.status,code);
    if(code===503){
      assert.equal(response.headers.get('retry-after'),'3');
      assert.deepEqual(await response.json(),{error:'mail_unavailable'});
    } else assert.equal((await response.json()).ok,true);
  };
  await health.check();await poll(200);
  available=false;await health.check();await poll(503);await poll(503);await poll(200,'health');
  available=true;await health.check();await poll(200);
  budget=false;await poll(503);await poll(503);
  budget=true;clock+=601;await poll(503);
  await health.check();await poll(200);assert.equal(checks,4);
  assert.equal(db.prepare('SELECT COUNT(*) n FROM codes').get().n,0);
  assert.deepEqual(events.filter(e=>e.event==='mail_health').map(e=>e.state),
    ['smtp_unavailable','ready','daily_limit','check_pending','ready']);
  assert.doesNotMatch(JSON.stringify(events),/private|example|@/);
});

test('a failed resend keeps the earlier challenge, expiry and remaining attempts intact',async t=>{
  let sent,fail=false;
  const f=isolated(t,async(_,code)=>{if(fail)throw Error('unavailable');sent=code;});
  const name='a@example.com',first=await f.send(name);
  const wrong=sent==='123456'?'000000':'123456';
  await assert.rejects(f.verify(first.challenge,wrong),/invalid_or_expired_code/);
  f.step(13);
  await assert.rejects(f.send(name),e=>e.status===429 && e.retryAfter===47);
  assert.equal(f.used(),1);
  f.step(48);
  fail=true;
  await assert.rejects(f.send(name),/mail_unavailable/);
  assert.equal(f.used(),2);
  const [row]=f.db.prepare('SELECT * FROM codes').all();
  assert.equal(row.id,first.challenge);
  assert.equal(row.attempts,1);
  assert.equal(row.expires,1800000600);
  assert.ok((await f.verify(first.challenge,sent)).token);
  await assert.rejects(f.verify(first.challenge,sent),/invalid_or_expired_code/);
});

test('a short write lock after SMTP acceptance never causes a second send or an unusable code',async t=>{
  const dir=mkdtempSync(join(tmpdir(),'rtx-mail-lock-'));
  const path=join(dir,'test.sqlite'),db=openStore(path),writer=new DatabaseSync(path);
  let sent=0,otp,release;
  t.after(()=>{
    clearImmediate(release);
    writer.close();db.close();rmSync(dir,{recursive:true,force:true});
  });
  db.exec('PRAGMA busy_timeout=1');
  const auth=authService(db,{secret:'local only'.repeat(4),now:()=>1800000000,sendCode:async(_,code)=>{
    ++sent;otp=code;
    writer.exec('BEGIN IMMEDIATE');
    release=setImmediate(()=>writer.exec('COMMIT'));
  }});
  const {challenge}=await auth.request({email:'local@example.com'},'office');
  assert.equal(sent,1);
  assert.equal(auth.mailUsage().used,1);
  assert.ok(auth.verify({challenge,code:otp},'office').token);
  assert.throws(()=>auth.verify({challenge,code:otp},'office'),/invalid_or_expired_code/);
});

test('a pending send cannot sign in, a successful resend replaces the old code and starts a fresh ten minutes',async t=>{
  let temp;
  const gate=Promise.withResolvers();
  const f=isolated(t,async(_,code)=>{if(temp){temp=code;await gate.promise;}else temp=code;});
  const email='test@example.com',first=await f.send(email),old=temp;
  f.step(61);
  const pending=f.send(email);
  const row=f.db.prepare('SELECT * FROM codes WHERE id<>?').get(first.challenge);
  assert.ok(row);
  await assert.rejects(f.verify(row.id,temp),/invalid_or_expired_code/);
  f.step(5);
  gate.resolve();
  const next=await pending;
  await assert.rejects(f.verify(first.challenge,old),/invalid_or_expired_code/);
  f.step(599);
  assert.ok((await f.verify(next.challenge,temp)).user);
});

test('pending and queued repeats coalesce; busy or timed-out waiters spend no code, sender or IP quota',async t=>{
  const delivery=mailQueue({parallel:1,waiting:1,waitMs:40});
  const gate=Promise.withResolvers();
  const f=isolated(t,async()=>gate.promise,{delivery});
  const first=f.send('a@example.com');
  const waiting=f.send('b@example.com');
  await assert.rejects(f.send('B@example.com','other'),/wait_before_resending/);
  await assert.rejects(f.send('full@example.com'),/mail_busy/);
  assert.deepEqual(await f.call('health'),{ok:true,protocol:1});
  assert.deepEqual(await f.call('health/mail'),{ok:true});
  await assert.rejects(waiting,/mail_busy/);
  assert.equal(f.used(),1);
  assert.equal(f.db.prepare("SELECT count FROM limits WHERE key LIKE 'mail-ip:%'").get().count,1);
  gate.resolve();await first;
  await f.send('b@example.com');
  assert.deepEqual(delivery.stats(),{running:0,queued:0,peak:1,busy:1,expired:1});
});

test('shared networks: sixty different mailboxes can request and verify, cooldown spam never spends the shared quota',async t=>{
  const delivered=new Map();
  const f=isolated(t,async(name,code)=>delivered.set(name,code));
  for(let i=0;i<60;i++) {
    const email='user'+i+'@example.com',ticket=await f.send(email);
    if(!i)for(let j=0;j<12;j++)await assert.rejects(f.send(email),/wait_before_resending/);
    assert.ok((await f.verify(ticket.challenge,delivered.get(email))).token);
  }
  assert.equal(f.used(),60);
  await assert.rejects(f.send('queue@example.com'),/rate_limited/);
  await f.send('queue@example.com','second-network');
  assert.equal(f.used(),61);
  f.step(3600);await f.send('queue@example.com');
  assert.throws(()=>serviceMailPolicy({MAIL_IP_PER_HOUR:'0'}),/invalid_network_limit/);
  assert.throws(()=>serviceMailPolicy({VERIFY_IP_PER_10MIN:'-1'}),/invalid_network_limit/);
});

test('busy public browsing does not lock out a sign-in, the health checks or an unrelated network',async t=>{
  const f=isolated(t,async()=>{});
  for(let i=0;i<360;i++)await f.call('capabilities');
  await assert.rejects(f.call('capabilities'),/rate_limited/);
  assert.equal((await f.call('health')).ok,true);
  assert.equal((await f.call('health/mail')).ok,true);
  assert.ok((await f.send('normal@example.com')).challenge);
  assert.equal((await f.call('capabilities',null,'different')).discover,1);
});

test('lost installation acknowledgements do not spend another shared-network installation slot',async t=>{
  const f=isolated(t,async()=>{});
  const id=randomUUID();
  f.db.exec("INSERT INTO users VALUES('a','test@example.com',0,0)");
  f.db.prepare("INSERT INTO recipes(id,author,game,updated,submission,content) VALUES(?,'a','steam:1',9,?,?)")
    .run(id,id,JSON.stringify({game:{name:'Local'},title:'Local',scheme:'a'}));
  const install=operation=>f.call('recipes/'+id+'/installs',{operation});
  const first=randomUUID();
  for(let i=0;i<30;i++){
    const op=i?randomUUID():first;
    await install(op);await install(op);
  }
  const delayed=randomUUID();
  await assert.rejects(install(delayed),/rate_limited/);
  assert.ok((await install(first)).ok);
  assert.equal((await f.call('discover')).totals.downloads,30);
  assert.equal(f.db.prepare('SELECT COUNT(*) n FROM recipe_installs').get().n,30);
  // Retrying across the minute boundary or switching networks must not lose
  // the delayed operation or count an already acknowledged one a second time.
  f.step(60);
  await install(first);
  await install(delayed);
  await f.call('recipes/'+id+'/installs',{operation:delayed},'other-network');
  assert.equal((await f.call('discover')).totals.downloads,31);
  assert.equal(f.db.prepare('SELECT COUNT(*) n FROM recipe_installs').get().n,31);
  assert.equal(f.db.prepare("SELECT SUM(count) n FROM limits WHERE key LIKE 'install:%'").get().n,31);
});

test('expiry maintenance bounds each transaction while expired records remain invalid',async t=>{
  const f=isolated(t,async()=>{});
  f.db.exec("INSERT INTO users VALUES('a','zz@example.com',0,0)");
  for(let i=0;i<533;i++) {
    f.db.prepare("INSERT INTO sessions VALUES(?,'a',1)").run(String(i));
    f.db.prepare("INSERT INTO codes VALUES(?,'a@example.com','0',1,0)").run(randomUUID());
    f.db.prepare('INSERT INTO limits VALUES(?,10,1)').run(String(i));
  }
  const sizes=()=>['codes','sessions','limits'].map(table=>f.db.prepare('SELECT count(*) n FROM '+table).get().n);
  assert.ok(cleanExpired(f.db,1800000000));assert.deepEqual(sizes(),[277,277,277]);
  assert.ok(cleanExpired(f.db,1800000000));assert.deepEqual(sizes(),[21,21,21]);
  assert.equal(cleanExpired(f.db,1800000000),false);assert.deepEqual(sizes(),[0,0,0]);
});

test('network budgets normalize mapped and rotating addresses; all lanes recover after a closed response',()=>{
  assert.equal(networkKey('::ffff:192.0.2.1'),networkKey('192.0.2.1'));
  assert.equal(networkKey('2001:db8::12:1'),networkKey('2001:0db8:0000:0000::2'));
  assert.notEqual(networkKey('2001:db8::1'),networkKey('2001:db8:1::1'));
  assert.throws(()=>networkKey('192.0.2.1, 192.0.2.2'),/proxy_header_required/);
  let t=0;
  const enter=admission(()=>t);
  const open=Array.from({length:16},()=>enter('POST','/v1/auth/code','shared'));
  assert.throws(()=>enter('POST','/v1/auth/code','shared'),/service_busy/);
  enter('POST','/v1/auth/verify','shared')();
  enter('POST','/v1/auth/code','another')();
  enter('GET','/v1/discover','shared')();
  for(const release of open){release();release();}
  for(let i=0;i<83;i++)enter('POST','/v1/auth/code','shared')();
  assert.throws(()=>enter('POST','/v1/auth/code','shared'),/service_busy/);
  t+=1000;enter('POST','/v1/auth/code','shared')();
});

test('HTTP login body limits are isolated, exact resend delay is surfaced without logging codes',async t=>{
  const f=isolated(t,async()=>{});
  const server=httpServer(f.api,{trustProxy:true});
  await new Promise(r=>server.listen(0,'127.0.0.1',r));
  t.after(()=>new Promise(r=>server.close(r)));
  const send=(body,path='auth/code')=>fetch('http://127.0.0.1:'+server.address().port+'/v1/'+path,{
    method:'POST',headers:{'Content-Type':'application/json','X-Real-IP':'192.0.2.2'},body:JSON.stringify(body)});
  const bad={email:'a'.repeat(1024)};
  assert.equal((await send(bad)).status,413);
  assert.equal((await send(bad,'recipes')).status,401);
  const address={email:'ok@example.com'};
  assert.equal((await send(address)).status,200);
  f.step(23);
  const retry=await send(address);
  assert.equal(retry.status,429);
  assert.equal(retry.headers.get('retry-after'),'37');
  assert.deepEqual(await retry.json(),{error:'wait_before_resending'});
  assert.equal(f.used(),1);
});
