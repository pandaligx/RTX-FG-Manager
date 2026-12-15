import {isIP} from 'node:net';
import {performance} from 'node:perf_hooks';
import {need} from './contracts.mjs';

// Normalize IPv4-mapped addresses and group temporary IPv6 addresses from
// the same /64. Never use X-Forwarded-For from the caller as an identity.
export function networkKey(address) {
  const type=isIP(address);
  need(type!==0 && !address.includes('%'),'proxy_header_required');
  if(type===4)return address;
  const v6=new URL('http://['+address+']/').hostname.slice(1,-1);
  const mapped=/^::ffff:([a-f0-9]+):([a-f0-9]+)$/.exec(v6);
  if(mapped) {
    const head=parseInt(mapped[1],16),tail=parseInt(mapped[2],16);
    return [head>>8,head&255,tail>>8,tail&255].join('.');
  }
  const [start,end='']=v6.split('::');
  const left=start?start.split(':'):[],right=end?end.split(':'):[];
  return [...left,...Array(8-left.length-right.length).fill('0'),...right].slice(0,4).join(':')+'::/64';
}

// Bound buffers and active responses *before* reading a body. Each class has
// an independent allowance. Mail, login, ordinary reads and writes cannot
// exhaust each other's slots. Release all slots on abort as well as success.
export function admission(clock=()=>performance.now()) {
  function lane(maximum,perNetwork,perSecond) {
    const active=new Map();
    let total=0,credit=perSecond,previous=clock();
    return network=>{
      const t=clock(),n=active.get(network)||0;
      credit=Math.min(perSecond,credit+Math.max(0,t-previous)*perSecond/1000);
      previous=t;
      need(credit>=1 && total<maximum && n<perNetwork,'service_busy',503);
      credit--;total++;
      active.set(network,n+1);
      let held=true;
      return ()=>{
        if(!held)return;
        held=false;
        total--;
        const left=active.get(network)-1;
        if(left===0)active.delete(network);
        else active.set(network,left);
      };
    };
  }
  const reads=lane(128,48,1000), writes=lane(64,24,200), send=lane(48,16,100);
  const verify=lane(48,24,160), staticFiles=lane(48,24,240);
  return (method,path,network)=>{
    if(method==='GET') {
      if(path==='/v1/health' || path==='/v1/health/mail')return;
      return path.startsWith('/v1/') ? reads(network) : staticFiles(network);
    }
    if(path==='/v1/auth/code')return send(network);
    if(path==='/v1/auth/verify')return verify(network);
    return writes(network);
  };
}
