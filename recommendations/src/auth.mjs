import { createHmac, randomBytes, randomInt, randomUUID, timingSafeEqual } from 'node:crypto';
import { ApiError, need, email, exact, digest, uuid } from './contracts.mjs';
import { setTimeout as delay } from 'node:timers/promises';
import { isStoreBusy, limit, transaction } from './store.mjs';
import { mailQueue } from './mail-queue.mjs';

const DAY = 86400;
const mailBucket = t => Math.floor(t / DAY) * DAY;
const validLimit = n => Number.isSafeInteger(n) && n >= 0 && n <= 10000;

// Yield to other requests between short SQLite waits. Only repeat the
// idempotent local write, never the quota reservation or SMTP delivery.
async function finishChallenge(write) {
  for (let attempt=0;;attempt++) {
    try {return write();}
    catch (error) {
      if (attempt>=2 || !isStoreBusy(error)) throw error;
      await delay(attempt===0 ? 25 : 75);
    }
  }
}

export function configuredMailLimit(value) {
  // Only an explicit zero may disable the shared daily ceiling.
  if (value === '0') return 0;
  const limit = Number(value || 100);
  need(validLimit(limit) && limit > 0, 'invalid_mail_limit', 503);
  return limit;
}

export function mailUsage(db, limit, t) {
  const bucket = mailBucket(t);
  const used = db.prepare("SELECT count FROM limits WHERE key='mail-total' AND bucket=?").get(bucket)?.count ?? 0;
  return { used, limit, resetAt:bucket + DAY };
}

export function authService(db, { secret, sendCode, now, dailyMailLimit = 100, adminEmail = '',
  delivery=mailQueue({parallel:6,waiting:0}), mailIpLimit=10, verifyIpLimit=30 }) {
  need(typeof secret === 'string' && secret.length >= 32, 'server_secret_required', 503);
  need(validLimit(dailyMailLimit),'invalid_mail_limit',503);
  const hash = value => createHmac('sha256', secret).update(value).digest('hex');
  const fingerprint = value => hash(value).slice(0, 40);
  const admin = adminEmail ? email(adminEmail) : '';
  const countMail = db.prepare(`INSERT INTO limits(key,bucket,count) VALUES('mail-total',?,1)
    ON CONFLICT(key,bucket) DO UPDATE SET count=count+1`);
  const recentCode=db.prepare('SELECT expires FROM codes WHERE email=? ORDER BY expires DESC LIMIT 1');
  function checkCooldown(address,t) {
    const recent=recentCode.get(address);
    if(recent && recent.expires>t+540) {
      const error=new ApiError('wait_before_resending',429);
      error.retryAfter=Math.min(60,recent.expires-t-540);
      throw error;
    }
  }
  return {
    fingerprint,
    mailUsage: () => mailUsage(db, dailyMailLimit, now()),
    user(header, required = false) {
      if (!header) { need(!required, 'login_required', 401); return null; }
      need(typeof header === 'string' && /^Bearer [A-Za-z0-9_-]{43}$/.test(header), 'session_expired', 401);
      const user = db.prepare(`SELECT u.*,s.expires FROM sessions s JOIN users u ON u.id=s.user
        WHERE s.hash=? AND s.expires>?`).get(digest(header.slice(7)), now());
      need(user && !user.blocked, 'session_expired', 401);
      return { id: user.id, email: user.email, admin: !!admin && user.email === admin, expires: user.expires };
    },
    async request(body, ip) {
      exact(body, ['email']);
      const address = email(body.email);
      checkCooldown(address,now());
      return delivery.run(address,async()=>{
        const id=randomUUID(), code=String(randomInt(0,1000000)).padStart(6,'0'), t=now();
        // Reserve atomically when a slot opens. A pending challenge has no
        // attempts left and can never verify. Keep the last issued code usable.
        transaction(db,()=>{
          checkCooldown(address,t);
          limit(db,'mail-email:'+fingerprint(address),t,3600,5);
          limit(db,'mail-ip:'+fingerprint(ip),t,3600,mailIpLimit);
          if(dailyMailLimit===0)countMail.run(mailBucket(t));
          else limit(db,'mail-total',t,DAY,dailyMailLimit);
          db.prepare('INSERT INTO codes(id,email,hash,expires,attempts) VALUES(?,?,?,?,5)')
            .run(id,address,hash(id+':'+code),t+600);
        });
        try { await sendCode(address,code); }
        catch {
          await finishChallenge(()=>db.prepare('DELETE FROM codes WHERE id=?').run(id));
          throw new ApiError('mail_unavailable',503);
        }
        await finishChallenge(()=>transaction(db,()=>{
          const accepted=db.prepare('UPDATE codes SET attempts=0,expires=? WHERE id=?').run(now()+600,id);
          need(accepted.changes===1,'mail_unavailable',503);
          db.prepare('DELETE FROM codes WHERE email=? AND id<>?').run(address,id);
        }));
        return {challenge:id,expiresIn:600,retryAfter:60};
      });
    },
    verify(body, ip) {
      exact(body, ['challenge','code']);
      need(uuid(body.challenge) && typeof body.code === 'string' && /^\d{6}$/.test(body.code), 'invalid_code');
      const t = now();
      limit(db, 'verify:' + fingerprint(ip), t, 600, verifyIpLimit);
      // Failed attempts must commit too; throwing inside this transaction would undo them.
      const result = transaction(db, () => {
        const row = db.prepare('SELECT * FROM codes WHERE id=?').get(body.challenge);
        if (!row || row.expires <= t || row.attempts >= 5) return null;
        db.prepare('UPDATE codes SET attempts=attempts+1 WHERE id=?').run(row.id);
        if (!timingSafeEqual(Buffer.from(row.hash,'hex'),Buffer.from(hash(row.id+':'+body.code),'hex'))) return null;
        db.prepare('DELETE FROM codes WHERE id=?').run(row.id);
        let user = db.prepare('SELECT * FROM users WHERE email=?').get(row.email);
        if (user?.blocked) return null;
        if (!user) {
          user = { id: randomUUID(), email: row.email };
          db.prepare('INSERT INTO users(id,email,created) VALUES(?,?,?)').run(user.id,user.email,t);
        }
        const token = randomBytes(32).toString('base64url'), expiresAt = t + 30*86400;
        // Bounded retained sessions, oldest sessions become invalid first.
        db.prepare(`DELETE FROM sessions WHERE user=? AND hash NOT IN
          (SELECT hash FROM sessions WHERE user=? ORDER BY expires DESC LIMIT 4)`).run(user.id,user.id);
        db.prepare('INSERT INTO sessions VALUES(?,?,?)').run(digest(token),user.id,expiresAt);
        return { token, expiresAt, user: { id:user.id, admin:!!admin && user.email===admin } };
      });
      need(result, 'invalid_or_expired_code', 401);
      return result;
    },
    logout(header) { if (header) db.prepare('DELETE FROM sessions WHERE hash=?').run(digest(header.slice(7))); },
  };
}
