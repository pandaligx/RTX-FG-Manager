import {ApiError,need} from './contracts.mjs';

// A single service process owns one SMTP pool. Limit work *before* the transport
// sees it, not with Promise.race around sendMail (a timed-out send may still
// go through). Waiters have not reserved a quota or invalidated an old code.
export function mailQueue({parallel=2, waiting=22, waitMs=3500}={}) {
  need(Number.isInteger(parallel) && parallel>=1 && parallel<=16 &&
    Number.isInteger(waiting) && waiting>=0 && waiting<=128 &&
    Number.isInteger(waitMs) && waitMs>0 && waitMs<=10000,'invalid_mail_queue',503);
  const pending=new Set(), queue=[];
  let running=0, expired=0, busy=0, peak=0;
  async function run(address,send) {
    need(!pending.has(address),'wait_before_resending',429);
    if (running>=parallel && queue.length>=waiting) {
      busy++;
      throw new ApiError('mail_busy',503);
    }
    pending.add(address);
    try {
      if (running>=parallel) {
        await new Promise((resolve,reject)=>{
          const ticket={resolve,timer:setTimeout(()=>{
            const pos=queue.indexOf(ticket);
            if(pos<0)return;
            queue.splice(pos,1);
            expired++;
            reject(new ApiError('mail_busy',503));
          },waitMs)};
          queue.push(ticket);
          peak=Math.max(peak,queue.length);
        });
      } else running++;
      try { return await send(); }
      finally {
        // Hand off this slot directly, no race to fill the opening.
        const ticket=queue.shift();
        if(ticket) {clearTimeout(ticket.timer);ticket.resolve();}
        else running--;
      }
    } finally {pending.delete(address);}
  }
  return {run,stats:()=>({running,queued:queue.length,peak,busy,expired})};
}

// A shared school, office or carrier network can contain many real users. The
// per-email wait, attempt budget and expiry are unchanged. Never infer a user's
// identity from forwarded headers other than the proxy's verified real IP.
export function serviceMailPolicy(env) {
  const value=(key,defaultValue)=>{
    const n=Number(env[key] || defaultValue);
    need(Number.isSafeInteger(n) && n>0 && n<=10000,'invalid_network_limit',503);
    return n;
  };
  return {mailIpLimit:value('MAIL_IP_PER_HOUR',60), verifyIpLimit:value('VERIFY_IP_PER_10MIN',120),
    delivery:mailQueue()};
}
