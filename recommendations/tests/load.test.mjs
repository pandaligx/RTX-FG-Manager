import {test} from 'node:test';
import assert from 'node:assert/strict';
import {request} from 'node:http';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {openStore} from '../src/store.mjs';
import {publicIndex,trafficLimit} from '../src/feed.mjs';
import {httpServer} from '../src/http.mjs';

test('public index is bounded and invalidated by both local and external writes',t=>{
  const dir=mkdtempSync(join(tmpdir(),'rtxfg-index-')),file=join(dir,'test.sqlite');
  const db=openStore(file),other=openStore(file);
  t.after(()=>{db.close();other.close();rmSync(dir,{recursive:true,force:true});});
  const cached=publicIndex(db);
  let calls=0;
  const read=(key,now=10)=>cached(key,now,()=>++calls);
  assert.equal(read('a'),read('a'));
  assert.equal(read('a',14),1);
  assert.equal(read('a',15),2);
  assert.equal(read('a',9),3);
  other.exec("INSERT INTO service_state VALUES('change','1')");
  assert.equal(read('a',9),4);
  db.exec("UPDATE service_state SET value='2'");
  assert.equal(read('a',9),5);
  for(let i=0;i<256;i++)read(String(i),9);
  assert.equal(read('a',9),262);
  cached('big',10,()=>Array(50000).fill('a'));
  assert.equal(read('big'),263);
});

test('bounded IP table maintains the original rate limit and overflows to durable limits',()=>{
  let fallback=0;
  const account=trafficLimit(()=>{fallback++;},1);
  for(let i=0;i<180;i++) account('ip',60);
  assert.throws(()=>account('ip',119),/rate_limited/);
  account('second',119);
  assert.equal(fallback,1);
  account('second',120);
  assert.equal(fallback,1);
});

test('proxy requests are bounded, reject conflicting identity headers and return retryable busy responses',async t=>{
  const db=openStore(':memory:');
  assert.ok(db.prepare('PRAGMA busy_timeout').get().timeout<=100);
  db.close();
  const server=httpServer(async ({url})=>{
    if(url.pathname==='/v1/busy') throw Object.assign(Error('not public'),{code:'ERR_SQLITE_ERROR',errcode:5});
    return {ok:true};
  },{trustProxy:true});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  t.after(()=>new Promise(resolve=>server.close(resolve)));
  const send=(path,headers={})=>new Promise((resolve,reject)=>{
    const req=request({host:'127.0.0.1',port:server.address().port,path,
      headers:{'x-real-ip':'127.0.0.1',...headers}},res=>{
        const chunks=[];
        res.on('data',chunk=>chunks.push(chunk));
        res.on('end',()=>resolve({status:res.statusCode,retry:res.headers['retry-after'],body:JSON.parse(Buffer.concat(chunks).toString())}));
      });
    req.once('error',reject);
    req.end();
  });
  const path='/v1/health';
  assert.equal((await send(path,{'x-real-ip':['127.0.0.1','127.0.0.2']})).status,400);
  assert.equal((await send(path,{authorization:['Bearer a','Bearer b']})).status,400);
  assert.equal((await send(path,Object.fromEntries(Array.from({length:74},(_,i)=>['x-h'+i,'1'])))).status,200);
  assert.equal((await send(path,Object.fromEntries(Array.from({length:98},(_,i)=>['x-h'+i,'1'])))).status,431);
  assert.deepEqual(await send('/v1/busy'),{status:503,retry:'3',body:{error:'service_busy'}});
  assert.equal((await send(path)).status,200);
});
