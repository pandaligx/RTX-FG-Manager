// Only the administrator sees diagnostic categories. Never persist SMTP replies,
// addresses, commands, credentials or codes. A probe never sends a message.
const normalMs=300_000, retryMs=[20_000,60_000,120_000,normalMs];
const reasons=new Map([
  ['EAUTH','auth'],['ENOAUTH','auth'],['EDNS','dns'],['ETIMEDOUT','timeout'],
  ['ECONNECTION','connection'],['ESOCKET','connection'],['ETLS','tls'],['EREQUIRETLS','tls'],
]);
function problem(error) {
  if (error?.responseCode===421) return 'connection';
  if (error?.responseCode===530 || error?.responseCode===535) return 'auth';
  return reasons.get(error?.code);
}
function recipientOnly(error) {
  // 450 (mailbox unavailable) and enhanced address/mailbox codes are
  // recipient-specific. Never swallow server shutdowns or DATA rejections.
  if(error?.code!=='EENVELOPE' || !/^RCPT\b/i.test(error.command || '') || problem(error))return false;
  return error.responseCode>=500 || error.responseCode===450 || /^4\d\d[ -]4\.[12]\.\d\b/.test(error.response || '');
}

export function mailHealth({verify,sendCode,read=()=>null,write=()=>{},log=()=>{},
  now=()=>Math.floor(Date.now()/1000),quota=()=>true}) {
  let delivery=read() || {failed:false,lastAcceptedAt:null};
  let probe={ok:false,checkedAt:null},pending,timer,active=false,serial=0,failures=0,dirty=false;
  let observed='ready';

  // A diagnostic write is not part of the OTP transaction. In particular it
  // must not revoke an accepted code or start a second SMTP attempt.
  function report(event) {
    try {log(event);}
    catch { /* A broken diagnostics stream must not change the SMTP outcome. */ }
  }
  function persist() {
    try {write(delivery);dirty=false;}
    catch {
      if(!dirty)report({event:'mail_status_write_failed',at:now()});
      dirty=true;
    }
  }
  function failure(source,reason) {
    const last=delivery.lastIssue;
    if(last && last.recoveredAt===null && last.reason===reason && last.source===source) {
      if(dirty)persist();
      return;
    }
    const issue={source,reason,at:now(),recoveredAt:null};
    delivery={...delivery,lastIssue:issue};
    report({event:'mail_failure',...issue});
    persist();
  }
  function ready(accepted=false) {
    const at=now(),last=delivery.lastIssue;
    failures=0;
    probe={ok:true,checkedAt:at};
    if(accepted)delivery={...delivery,failed:false,lastAcceptedAt:at};
    if(!delivery.failed && last && last.recoveredAt===null) {
      delivery={...delivery,lastIssue:{...last,recoveredAt:at}};
      report({event:'mail_recovered',at,reason:last.reason});
      persist();
    } else if(accepted || dirty)persist();
  }
  function schedule() {
    if(!active)return;
    clearTimeout(timer);
    const fast=!probe.ok && !['auth','tls'].includes(probe.reason);
    const ms=fast?retryMs[Math.min(Math.max(0,failures-1),retryMs.length-1)]:normalMs;
    timer=setTimeout(()=>{void check();},ms);
    timer.unref?.();
  }
  function unavailable(source,reason) {
    failures++;
    probe={ok:false,checkedAt:now(),reason};
    failure(source,reason);
  }
  function check() {
    if(pending)return pending;
    const started=serial;
    let deadline;
    // Bound only verify(). Racing sendMail against a timer could strand a
    // usable message in transit and encourage duplicate sends.
    const timeout=new Promise((_,reject)=>{
      deadline=setTimeout(()=>reject({code:'ETIMEDOUT'}),20_000);
      deadline.unref?.();
    });
    pending=Promise.race([Promise.resolve().then(verify),timeout]).then(result=>{
      if(serial!==started)return;
      if(result===false)unavailable('probe','connection');
      else ready();
    },error=>{
      if(serial===started)unavailable('probe',problem(error) || 'connection');
    }).finally(()=>{
      clearTimeout(deadline);
      pending=null;
      if(serial===started)schedule();
    });
    return pending;
  }
  return {
    check,
    start() {
      if(active)return pending || Promise.resolve();
      active=true;
      // A previous stop invalidated any unfinished result. Let its transport
      // settle before starting a new probe and arming the next timer.
      return pending?pending.then(()=>active && check()):check();
    },
    stop() {active=false;serial++;clearTimeout(timer);},
    async sendCode(to,code) {
      try {await sendCode(to,code);}
      catch(error) {
        if(recipientOnly(error))throw error;
        const reason=problem(error);
        if(reason) {
          serial++;
          const first=probe.ok || !probe.checkedAt || probe.reason!==reason;
          if(first)unavailable('send',reason);
          // Repeated send failures must not keep postponing the next probe.
          if(first || pending)schedule();
        } else {
          // A rejection at DATA proves the connection worked, but verify()
          // cannot clear the send failure. Invalidate older probes as well.
          serial++;
          if(error?.command==='DATA')probe={ok:true,checkedAt:now()};
          delivery={...delivery,failed:true};
          failure('send','delivery');
          if(pending)schedule();
        }
        throw error;
      }
      const reschedule=!probe.ok || pending;
      serial++;
      ready(true);
      if(reschedule)schedule();
    },
    status() {
      const at=now();
      const fresh=probe.checkedAt!==null && at>=probe.checkedAt && at-probe.checkedAt<=600;
      const state=!fresh?'check_pending':!probe.ok?'smtp_unavailable':delivery.failed?'delivery_failed':!quota()?'daily_limit':'ready';
      // Correlate an actual health read with a monitor alarm, including stale
      // probes or a configured ceiling. Never log every public poll.
      if(observed!==state) {
        observed=state;
        report({event:'mail_health',state,at});
      }
      return {ok:state==='ready',state,checkedAt:probe.checkedAt,lastAcceptedAt:delivery.lastAcceptedAt,
        lastIssue:delivery.lastIssue ?? null,storagePending:dirty};
    },
  };
}
