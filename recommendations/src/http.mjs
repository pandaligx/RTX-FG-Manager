import { createServer } from 'node:http';
import { isIP } from 'node:net';
import { ApiError, need } from './contracts.mjs';

export function httpServer(api,{origin,trustProxy=false,assets=new Map()}={}) {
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
      if(req.method==='GET' && assets.has(url.pathname)) {
        const asset=assets.get(url.pathname); res.setHeader('Content-Type',asset.type); res.end(asset.bytes); return;
      }
      need(url.pathname.startsWith('/v1/'),'not_found',404);
      let body={};
      if(req.method!=='GET') {
        need(/^application\/json(?:\s*;|$)/i.test(req.headers['content-type'] || ''),'json_required',415);
        need(!req.headers['content-encoding'],'encoding_not_supported',415);
        need(!req.headers['content-length'] || Number(req.headers['content-length'])<=65536,'request_too_large',413);
        const chunks=[]; let bytes=0;
        for await(const chunk of req) { bytes+=chunk.length; need(bytes<=65536,'request_too_large',413); chunks.push(chunk); }
        try { body=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(Buffer.concat(chunks))); } catch { throw new ApiError('invalid_json'); }
      }
      let ip=req.socket.remoteAddress || 'unknown';
      // Enable only behind the bundled loopback proxy, which OVERWRITES X-Real-IP.
      if(trustProxy) { const real=req.headers['x-real-ip']; need(typeof real==='string' && isIP(real),'proxy_header_required',400); ip=real; }
      const value=await api({method:req.method,url,body,ip,headers:req.headers});
      res.setHeader('Content-Type','application/json; charset=utf-8'); res.end(JSON.stringify(value));
    } catch(error) {
      if(req.aborted || res.destroyed) return;
      if(!req.complete) res.setHeader('Connection','close');
      if (error.code==='ERR_SQLITE_ERROR' && [5,6].includes(error.errcode & 255)) error=new ApiError('service_busy',503);
      res.statusCode=error instanceof ApiError?error.status:500;
      if(res.statusCode===429) res.setHeader('Retry-After','60');
      if(res.statusCode===503) res.setHeader('Retry-After','3');
      res.setHeader('Content-Type','application/json; charset=utf-8');
      res.end(JSON.stringify({error:error instanceof ApiError?error.message:'internal_error'}));
      if(!(error instanceof ApiError)) console.error('request_failed'); // Never log payload, email, token or OTP.
    }
  });
  // The parser's byte limit still applies. Reject overflow explicitly
  // above instead of silently discarding late authentication headers.
  server.maxHeadersCount=0;
  server.maxConnections=512;
  server.maxRequestsPerSocket=1000;
  return server;
}
