import {test} from 'node:test';
import assert from 'node:assert/strict';
import {mailHealth} from '../src/mail-health.mjs';

test('Cached SMTP probes fail closed, detect authentication failure, recover and expire',async()=>{
  let time=1000,fail=false,calls=0;
  const m=mailHealth({now:()=>time,verify:async()=>{calls++;if(fail)throw Error('secret');},sendCode:async()=>{}});
  assert.equal(m.status().ok,false);
  await Promise.all([m.check(),m.check()]);assert.equal(calls,1);assert.equal(m.status().ok,true);
  for(let i=0;i<100;i++)m.status();assert.equal(calls,1);
  fail=true;await m.check();assert.equal(m.status().state,'smtp_unavailable');assert.ok(!JSON.stringify(m.status()).includes('secret'));
  fail=false;await m.check();assert.equal(m.status().ok,true);time+=601;assert.equal(m.status().state,'check_pending');
});
test('Accepted delivery clears failures, SMTP auth alone cannot clear send rejection, restart retains it',async()=>{
  let stored=null,fail=true,available=true;
  const options={verify:async()=>{},sendCode:async()=>{if(fail)throw Object.assign(Error('private reply'),{code:'EMESSAGE'});},read:()=>stored,write:v=>stored=v,quota:()=>available};
  let m=mailHealth(options);await m.check();
  await assert.rejects(m.sendCode('private@example.com','123456'));await m.check();assert.equal(m.status().state,'delivery_failed');
  m=mailHealth(options);await m.check();assert.equal(m.status().state,'delivery_failed');assert.ok(!JSON.stringify(stored).includes('private'));
  fail=false;await m.sendCode('private@example.com','123456');assert.equal(m.status().ok,true);
  available=false;assert.equal(m.status().state,'daily_limit');available=true;assert.equal(m.status().ok,true);
});
test('Recipient rejection is not a global outage but send-time authentication failure is',async()=>{
  let code='EENVELOPE';
  const m=mailHealth({verify:async()=>{},sendCode:async()=>{throw Object.assign(Error('private'),{code,command:'RCPT TO',responseCode:550});}});
  await m.check();await assert.rejects(m.sendCode('invalid@example.com','123456'));assert.equal(m.status().ok,true);
  code='EAUTH';await assert.rejects(m.sendCode('private@example.com','123456'));assert.equal(m.status().ok,false);
  await m.check();assert.equal(m.status().ok,true);
});

const smtpError=(code,command='CONN',responseCode)=>Object.assign(
  Error('sensitive@example.invalid 123456'),{code,command,responseCode,response:'private reply'});

test('a probe that started before a real delivery cannot undo the newer outcome',async()=>{
  const old=Promise.withResolvers();
  const m=mailHealth({verify:()=>old.promise,sendCode:async()=>{}});
  const first=m.check();
  await m.sendCode();
  old.reject(smtpError('ESOCKET'));
  await first;
  assert.equal(m.status().state,'ready');
  const next=Promise.withResolvers();
  const other=mailHealth({verify:()=>next.promise,sendCode:async()=>{throw smtpError('EAUTH');}});
  const second=other.check();
  await assert.rejects(other.sendCode());
  next.resolve(true);
  await second;
  assert.equal(other.status().state,'smtp_unavailable');
});

test('a recipient deferral stays local, while server shutdown and message rejection are visible',async()=>{
  let error=smtpError('EENVELOPE','RCPT TO',450);
  const m=mailHealth({verify:async()=>true,sendCode:async()=>{throw error;}});
  await m.check();
  await assert.rejects(m.sendCode());assert.equal(m.status().ok,true);
  error=smtpError('EENVELOPE','RCPT TO',421);
  await assert.rejects(m.sendCode());assert.equal(m.status().state,'smtp_unavailable');
  await m.check();assert.equal(m.status().ok,true);
  error=smtpError('EMESSAGE','DATA',451);
  await assert.rejects(m.sendCode());await m.check();assert.equal(m.status().state,'delivery_failed');
});

test('diagnostic writes cannot invalidate an accepted email, retry on the next check',async()=>{
  let blocked=true,stored;const logs=[];
  const m=mailHealth({now:()=>800,verify:async()=>true,sendCode:async()=>{},
    write:s=>{if(blocked)throw smtpError('ERR_SQLITE_ERROR');stored=s;},log:event=>logs.push(event)});
  await m.sendCode();
  assert.equal(m.status().ok,true);
  assert.equal(m.status().storagePending,true);
  blocked=false;await m.check();
  assert.equal(stored.failed,false);assert.equal(stored.lastAcceptedAt,800);
  assert.equal(m.status().storagePending,false);
  assert.doesNotMatch(JSON.stringify(logs),/private|sensitive|123456/);
});

test('probes recover early with a bounded backoff, never send codes or survive shutdown',async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  let calls=0,ok=false,sends=0;
  const m=mailHealth({verify:async()=>{calls++;if(!ok)throw smtpError('EDNS');},sendCode:async()=>{sends++;}});
  await m.start();
  assert.equal(m.status().state,'smtp_unavailable');
  const advance=async n=>{t.mock.timers.tick(n);await new Promise(r=>setImmediate(r));};
  for(const wait of [20000,60000,120000,300000,300000]) {
    const prev=calls;
    await advance(wait-1);assert.equal(calls,prev);
    await advance(1);assert.equal(calls,prev+1);
  }
  ok=true;await advance(300000);assert.equal(m.status().ok,true);
  await advance(299999);assert.equal(calls,7);
  await advance(1);assert.equal(calls,8);
  m.stop();await advance(900000);assert.equal(calls,8);assert.equal(sends,0);
});

test('a stalled check is bounded and late completion cannot replace the next result',{timeout:3000},async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  let calls=0;const stuck=Promise.withResolvers();
  const m=mailHealth({verify:()=>++calls===1?stuck.promise:true});
  const p=m.check();
  await new Promise(r=>setImmediate(r));
  t.mock.timers.tick(20000);
  await p;
  assert.equal(m.status().lastIssue.reason,'timeout');
  await m.check();assert.equal(m.status().ok,true);
  stuck.reject(smtpError('EAUTH'));await new Promise(r=>setImmediate(r));
  assert.equal(m.status().ok,true);
});

test('auth failures are never hammered, log is sanitized and recovery remains visible to administrators',async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  let calls=0,stored,tick=400;const events=[];
  const m=mailHealth({verify:async()=>{calls++;},now:()=>tick,write:s=>stored=s,log:e=>events.push(e),
    sendCode:async()=>{throw smtpError('EAUTH','AUTH LOGIN',535);}});
  await m.start();
  await assert.rejects(m.sendCode());await assert.rejects(m.sendCode());
  t.mock.timers.tick(299999);await new Promise(r=>setImmediate(r));assert.equal(calls,1);
  tick=700;t.mock.timers.tick(1);await new Promise(r=>setImmediate(r));assert.equal(calls,2);
  assert.equal(m.status().ok,true);assert.equal(m.status().lastIssue.reason,'auth');
  assert.equal(m.status().lastIssue.recoveredAt,700);
  assert.equal(events.filter(e=>e.event==='mail_failure').length,1);
  assert.equal(events.filter(e=>e.event==='mail_recovered').length,1);
  assert.doesNotMatch(JSON.stringify({events,stored,status:m.status()}),/private|sensitive|AUTH LOGIN|123456/);
  m.stop();
});

test('a repeated failure retries its pending record without logging or sending twice',async()=>{
  let stored,locked=true;const events=[];
  const m=mailHealth({verify:async()=>{throw smtpError('EDNS');},
    write:value=>{if(locked)throw Error('locked');stored=value;},log:event=>events.push(event)});
  await m.check();
  assert.equal(m.status().storagePending,true);
  locked=false;await m.check();
  assert.equal(m.status().storagePending,false);
  assert.equal(stored.lastIssue.reason,'dns');
  assert.equal(events.filter(e=>e.event==='mail_failure').length,1);
});

test('a failed diagnostic sink cannot change delivery, probe result or original error',async()=>{
  let reject=false;const smtp=smtpError('EAUTH');
  const m=mailHealth({verify:async()=>{throw smtp;},sendCode:async()=>{if(reject)throw smtp;},
    write:()=>{throw Error('locked');},log:()=>{throw Error('no output');}});
  await m.check();assert.equal(m.status().state,'smtp_unavailable');
  await m.sendCode();assert.equal(m.status().state,'ready');
  reject=true;
  await assert.rejects(m.sendCode(),error=>error===smtp);
  assert.equal(m.status().state,'smtp_unavailable');
});

test('stopping during a probe and restarting re-arms checks without overlapping transports',async t=>{
  t.mock.timers.enable({apis:['setTimeout']});
  const old=Promise.withResolvers();let calls=0;
  const m=mailHealth({verify:()=>++calls===1?old.promise:true});
  const first=m.start();
  m.stop();
  const second=m.start();
  await new Promise(r=>setImmediate(r));assert.equal(calls,1);
  old.reject(smtpError('EAUTH'));
  await Promise.all([first,second]);
  assert.equal(m.status().state,'ready');assert.equal(calls,2);
  t.mock.timers.tick(300000);await new Promise(r=>setImmediate(r));assert.equal(calls,3);
  m.stop();
});

test('a stale transport error cannot hide a newer delivery failure',async()=>{
  const old=Promise.withResolvers();
  const m=mailHealth({verify:()=>old.promise,sendCode:async()=>{throw smtpError('EMESSAGE','DATA',554);}});
  const checking=m.check();
  await assert.rejects(m.sendCode());
  old.reject(smtpError('EDNS'));await checking;
  assert.equal(m.status().lastIssue.reason,'delivery');
  assert.equal(m.status().state,'delivery_failed');
});
