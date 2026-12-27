// Opt-in bridge from the Windows archive test to the real API. No sockets,
// user accounts or mail servers. Input is the synthetic game fixture only.
import { readFileSync } from 'node:fs';
import { randomUUID } from 'node:crypto';
import assert from 'node:assert/strict';
import { openStore } from '../src/store.mjs';
import { createApi } from '../src/api.mjs';

const content=JSON.parse(readFileSync(0,'utf8'));
assert.equal(content.game.id,'steam:292030');
assert.equal(content.scheme,'rtx40mfg-1.3.3-hf2');
const db=openStore(':memory:');
try {
  let code;
  const api=createApi(db,{secret:'unit-test-'.repeat(5),now:()=>1800000000,
    sendCode:async(_,value)=>{code=value;},adminEmail:'admin@example.com'});
  const headers={'x-rtxfg-feedback':'16','x-rtxfg-renodx':'1','x-rtxfg-renodx-21':'1',
    'x-rtxfg-mfg171':'1','x-rtxfg-mfg172':'1','x-rtxfg-native-streamline':'1',
    'x-rtxfg-yanyun-nr':'1','x-rtxfg-optiscaler-sl':'1',
    accept:'application/json, application/vnd.rtxfg.cards-v2+json, application/vnd.rtxfg.mfg180+json, application/vnd.rtxfg.mfg-asi-v1+json, application/vnd.rtxfg.mfg182-v1+json'};
  const call=(method,path,body,extra={})=>api({method,url:new URL(path,'http://localhost'),
    body,ip:'fixture',headers:{...headers,...extra}});
  const {challenge}=await call('POST','/v1/auth/code',{email:'player@example.com'});
  const {token}=await call('POST','/v1/auth/verify',{challenge,code});
  const posted=await call('POST','/v1/recipes',{submission:randomUUID(),content},{authorization:'Bearer '+token});
  const page=await call('GET','/v1/recipes?game='+content.game.id);
  assert.equal(page.total,1);
  const card=page.items[0];
  assert.equal(card.id,posted.id);
  assert.deepEqual(card.content.mfgAsi,content.mfgAsi);
  assert.deepEqual(card.content.presets,content.presets);
  process.stdout.write(JSON.stringify(card.content));
} finally {
  db.close();
}
