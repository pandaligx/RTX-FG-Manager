import { createServer } from 'node:http';
import { admission,networkKey } from './admission.mjs';
import { ApiError, need } from './contracts.mjs';

export function httpServer(api,{origin,trustProxy=false,assets=new Map()}={}) {
  const enter=admission();
  // Slow readers must not retain an unbounded number of large card or
  // thumbnail responses. Leave health checks independent of this budget.
  const outgoingLimit=24*1024*1024;
  let outgoing=0;
  function send(res,bytes,type,health=false) {
    const size=Buffer.byteLength(bytes);
    if (!health) {
      need(outgoing+size<=outgoingLimit,'service_busy',503);
      outgoing+=size;
      let active=true;
      const done=()=>{if(active){active=false;outgoing-=size;}};
      res.once('finish',done);res.once('close',done);
    }
    res.setHeader('Content-Type',type);
    res.setHeader('Content-Length',size);
    res.end(bytes);
  }
  const server=createServer({
    requestTimeout:30000,headersTimeout:10000,keepAliveTimeout:5000,
    connectionsCheckingInterval:2000,maxHeaderSize:24576,
  },async(req,res)=>{
    res.setHeader('X-Content-Type-Options','nosniff');
    res.setHeader('Cache-Control','no-store');
    res.setHeader('Referrer-Policy','no-referrer');
    res.setHeader('Content-Security-Policy',"default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'");
    try {
      // Check the complete header list before Node coalesces repeated fields.
      need(req.rawHeaders.length<=192,'too_many_headers',431);
      for (const key of ['authorization','origin','x-real-ip','content-type']) {
        need((req.headersDistinct[key]?.length ?? 0)<=1,'duplicate_header');
      }
      need(['GET','POST','PUT','DELETE'].includes(req.method),'method_not_allowed',405);
      need(req.url.startsWith('/') && !req.url.startsWith('//') && !req.url.includes('\\'),'invalid_url');
      const url=URL.parse(req.url,'http://localhost');
      need(url,'invalid_url');
      if (req.method==='GET') need(!req.headers['transfer-encoding'] && (!req.headers['content-length'] || req.headers['content-length']==='0'),'unexpected_body');
      need(!req.headers.origin || req.headers.origin===origin,'origin_not_allowed',403);
      need(req.url.length<=4096,'invalid_url',414);
      // TRUST_PROXY requires a loopback-only port and a reverse proxy that
      // overwrites X-Real-IP. Never fall back to a client-supplied alternative.
      const real=trustProxy?req.headers['x-real-ip']:req.socket.remoteAddress;
      need(typeof real==='string','proxy_header_required');
      const ip=networkKey(real);
      const health=req.method==='GET' && ['/v1/health','/v1/health/mail'].includes(url.pathname);
      need(health || outgoing<outgoingLimit,'service_busy',503);
      const release=enter(req.method,url.pathname,ip);
      if(release) {
        res.once('finish',release);
        res.once('close',release);
      }
      if(req.method==='GET' && assets.has(url.pathname)) {
        const asset=assets.get(url.pathname); send(res,asset.bytes,asset.type); return;
      }
      need(url.pathname.startsWith('/v1/'),'not_found',404);
      let body={};
      if(req.method!=='GET') {
        need(/^application\/json(?:\s*;|$)/i.test(req.headers['content-type'] || ''),'json_required',415);
        need(!req.headers['content-encoding'],'encoding_not_supported',415);
        const maximum=url.pathname.startsWith('/v1/auth/') ? 1024 : 65536;
        need(!req.headers['content-length'] || Number(req.headers['content-length'])<=maximum,'request_too_large',413);
        const chunks=[]; let bytes=0;
        for await(const chunk of req) { bytes+=chunk.length; need(bytes<=maximum,'request_too_large',413); chunks.push(chunk); }
        try { body=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(Buffer.concat(chunks))); } catch { throw new ApiError('invalid_json'); }
      }
      const value=await api({method:req.method,url,body,ip,headers:req.headers});
      if(!req.aborted && !res.destroyed)send(res,JSON.stringify(value),'application/json; charset=utf-8',health);
    } catch(error) {
      if(req.aborted || res.destroyed) return;
      if(!req.complete) res.setHeader('Connection','close');
      if (error.code==='ERR_SQLITE_ERROR' && [5,6].includes(error.errcode & 255)) error=new ApiError('service_busy',503);
      res.statusCode=error instanceof ApiError?error.status:500;
      if(res.statusCode===429) res.setHeader('Retry-After',String(error.retryAfter || 60));
      if(res.statusCode===503) res.setHeader('Retry-After','3');
      res.setHeader('Content-Type','application/json; charset=utf-8');
      res.end(JSON.stringify({error:error instanceof ApiError?error.message:'internal_error'}));
      if(!(error instanceof ApiError)) console.error('request_failed'); // Never log payload, email, token or OTP.
    }
  });
  // The parser's byte limit still applies. Reject overflow explicitly
  // above instead of silently discarding late authentication headers.
  server.maxHeadersCount=0;
  server.setTimeout(30000);
  server.maxConnections=512;
  server.maxRequestsPerSocket=1000;
  return server;
}
