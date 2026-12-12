import { randomUUID } from 'node:crypto';
import {presetMetadata} from './presets.mjs';
import { ApiError, exact, need, recipe, gameId, text, uuid, legacyNotes, NOTES_LIMIT } from './contracts.mjs';
import { hasYanyunKit, kitVisibilitySql } from './runtimes.mjs';
import { authService } from './auth.mjs';
import { gameDirectory } from './games.mjs';
import { cleanExpired, limit, transaction, selectRecipes, publicRecipe, deleteRecipe } from './store.mjs';

export function createApi(db, options) {
  const now = options.now || (() => Math.floor(Date.now()/1000));
  const auth = authService(db, { ...options, now });
  const games=gameDirectory(db,options.games || []);
  let lastCleanup = 0;
  const lookup = id => db.prepare(selectRecipes + ' WHERE r.id=?').get(id);
  return async ({ method, url, headers = {}, body = {}, ip = 'local' }) => {
    const t = now(), route = url.pathname;
    if (t-lastCleanup>3600) { cleanExpired(db,t); lastCleanup=t; }
    limit(db,'read:' + auth.fingerprint(ip),t,60,180);
    if (method === 'GET' && route === '/v1/health') return { ok:true, protocol:1 };
    if (method === 'GET' && route === '/v1/capabilities') return { presets:1, runtimes:1, dlssg041:1, delta041:1, delta6:1, mfg161:1, mfg171:1, mfg172:1, creatorLinks:1, authorName:1, encore150:1, encore153:1, encore200:1, encore210:1, encore220:1, encore230:1, encore240:1, encore250:1, encore270:1, pipo042:1, nativeStreamline:1, yanyunNr:1, recipeInstalls:1, anr:1, notesLimit:NOTES_LIMIT };
    if (method === 'GET' && route === '/v1/preset-metadata') return presetMetadata();
    if (method === 'GET' && route === '/v1/health/mail') {
      need(options.mailHealth?.().ok,'mail_unavailable',503);
      return {ok:true};
    }
    if (method === 'POST' && route === '/v1/auth/code') return auth.request(body,ip);
    if (method === 'POST' && route === '/v1/auth/verify') return auth.verify(body,ip);
    const install = /^\/v1\/recipes\/([a-f0-9-]{36})\/installs$/.exec(route);
    if (method === 'POST' && install) {
      exact(body,['operation']);
      need(uuid(body.operation),'invalid_operation');
      const id = install[1], row = lookup(id);
      need(row && row.status==='visible' && !db.prepare('SELECT blocked FROM users WHERE id=?').get(row.author).blocked,'install_target_gone',410);
      limit(db,'install:'+auth.fingerprint(ip),t,60,30);
      db.prepare('INSERT OR IGNORE INTO recipe_installs(recipe,operation) VALUES(?,?)').run(id,body.operation);
      return {ok:true};
    }
    const user = auth.user(headers.authorization, method!=='GET');
    // Older test clients reject unknown JSON fields. Opt in to the feedback extension.
    const supportsInstalls = headers['x-rtxfg-recipe-installs'] === '1';
    const feedback=headers['x-rtxfg-feedback'];
    const supportsKit = feedback === '16' && headers['x-rtxfg-yanyun-nr'] === '1';
    const checkKit = content => need(supportsKit || !hasYanyunKit(content.runtimes),'client_update_required',409);
    const delta041=headers['x-rtxfg-delta041']==='1';
    const supportsDelta6=headers['x-rtxfg-delta6']==='1';
    const delta6=content=>content.scheme==='rtxfg-0.4.1-dx12-vulkan' && content.presets
      && ['values','defaults'].some(part=>Number(content.presets[part]?.max_generated_frames)>3);
    const mfg171=headers['x-rtxfg-mfg171']==='1';
    const creatorLinks = headers['x-rtxfg-creator-links'] === '1';
    const supportsAuthorName = headers['x-rtxfg-author-name'] === '1';
    const mfg172 = headers['x-rtxfg-mfg172'] === '1';
    const supportsEncore240=headers['x-rtxfg-encore240']==='1';
    const supportsEncore270=headers['x-rtxfg-encore270']==='1';
    const unsupportedPreset = content => content.presets && (
      content.scheme==='pipo-sm86-10' && headers['x-rtxfg-pipo042']!=='1'
      || content.scheme==='optiscaler-nr-presr-mfg' && headers['x-rtxfg-optiscaler-nr']!=='1'
      || content.scheme==='optiscaler-nr-presr-mfg' && headers['x-rtxfg-optiscaler-01010']!=='1'
        && ['nr_reapply_2','nr_reapply_3','ampere_fg_kernel','xe_dynamic','xe_protect_ui'].some(k=>Object.hasOwn(content.presets.values,k))
      || content.presets.profile==='rtx_encore_json_v4' && headers['x-rtxfg-encore250']!=='1'
        && ['values','defaults'].some(part=>content.presets[part]?.dlssWithoutGameDlssEngine==='mwsr')
    );
    const encore240=p=>p?.profile==='rtx_encore_json_v4' && ['values','defaults'].some(part=>
      [1,2,3,4].some(n=>Object.hasOwn(p[part],`nrPass${n}Placement`))
      || Object.hasOwn(p[part],'dlssCustomScale') && Number(p[part].dlssCustomScale)<50);
    const newMfg=p=>p?.profile==='rtxmfg_universal_133' && ['values','defaults'].some(part=>['rtx_nr_model','rtx_nr_structure','rtx_nr_tone','rtx_nr_character_mask','rtx_nr_character'].some(k=>Object.hasOwn(p[part],k)));
    const newEncore=p=>p?.profile==='rtx_encore_json_v4' && (['xessTensorCores','xefgTensorCores','reflexMode','overlayShowLatency'].some(k=>Object.hasOwn(p.values,k)) || p.values.frameGenerationEngine==='dlss-fg' || p.defaults.frameGenerationEngine==='dlss-fg');
    const encore153=p=>p?.profile==='rtx_encore_json_v4' && (Object.hasOwn(p.values,'vsync') || p.values.dlssRrPreset==='f' || p.defaults.dlssRrPreset==='f');
    const encore200=p=>p?.profile==='rtx_encore_json_v4' && ['values','defaults'].some(part=>['dlssWithoutGameDlss','dlssWithoutGameDlssEngine','dlssWithoutGameDlssOutput','presentOpticalFlow','nrWithoutGameDlss','frameGenerationWithoutGameFg'].some(k=>Object.hasOwn(p[part],k)) || p[part].flipMeteringBypass==='auto' || p[part].dlssRenderScale==='ultra');
    const encore210=p=>p?.profile==='rtx_encore_json_v4' && ['values','defaults'].some(part=>Object.hasOwn(p[part],'xefgSourcePacing'));
    const encore220=p=>p?.profile==='rtx_encore_json_v4' && ['values','defaults'].some(part=>['overrideAutoFrameGeneration','spatialSharpness','spatialAa','spatialAaPlacement','spatialAaQuality'].some(k=>Object.hasOwn(p[part],k)) || p[part].dlssWithoutGameDlssEngine==='nis');
    const encore230=p=>p?.profile==='rtx_encore_json_v4' && ['values','defaults'].some(part=>['xefgSourcePacingMode','xefgSourcePacingLossPercent','xefgSourcePacingManualDetection','xefgSourcePacingManualAdjustments','nrExposureMode'].some(k=>Object.hasOwn(p[part],k)) || p[part].nrPlacement==='present' || p[part].presentOpticalFlow==='game' || p[part].dlssWithoutGameDlssEngine==='fsr1');
    const nativeSL = headers['x-rtxfg-native-streamline'] === '1';
    const privateSL = headers['x-rtxfg-optiscaler-sl'] === '1';
    const visibleSL = c => (c.kind!=='streamline' || nativeSL) && (c.kind!=='optiscaler-sl' || privateSL);
    const addedFg=r=>r?.components.some(c=>c.kind==='encorefg');
    const crossStore=['4','5','6','7','8','9','10','11','12','13','14','15','16'].includes(feedback);
    const context=url.searchParams.get('game');
    const card = (row,requested=context) => {
      const result=publicRecipe(db,row,user,['2','3','4','5','6','7','8','9','10','11','12','13','14','15','16'].includes(feedback),['3','4','5','6','7','8','9','10','11','12','13','14','15','16'].includes(feedback),['5','6','7','8','9','10','11','12','13','14','15','16'].includes(feedback));
      if (supportsInstalls) result.downloads = Number(row.downloads);
      if(!['6','7','8','9','10','11','12','13','14','15','16'].includes(feedback)) delete result.content.presets;
      if(!['7','8','9','10','11','12','13','14','15','16'].includes(feedback)) delete result.content.runtimes;
      if((!nativeSL || !privateSL) && result.content.runtimes){
        result.content.runtimes.components=result.content.runtimes.components.filter(visibleSL);
        if(!result.content.runtimes.components.length)delete result.content.runtimes;
      }
      if(!['9','10','11','12','13','14','15','16'].includes(feedback) && result.content.presets?.profile==='upstream041') delete result.content.presets;
      if(!['10','11','12','13','14','15','16'].includes(feedback) && result.content.scheme==='mfg-unlocker-1.6.1-compat') delete result.content.presets;
      if(!['11','12','13','14','15','16'].includes(feedback) && newEncore(result.content.presets)) delete result.content.presets;
      if(!['12','13','14','15','16'].includes(feedback) && encore153(result.content.presets)) delete result.content.presets;
      if(!['13','14','15','16'].includes(feedback) && encore200(result.content.presets)) delete result.content.presets;
      if(!['13','14','15','16'].includes(feedback) && addedFg(result.content.runtimes)) delete result.content.runtimes;
      if(!['14','15','16'].includes(feedback) && encore210(result.content.presets)) delete result.content.presets;
      if(!['15','16'].includes(feedback) && encore220(result.content.presets)) delete result.content.presets;
      if(feedback!=='16' && encore230(result.content.presets)) delete result.content.presets;
      if(!delta041 && result.content.scheme==='rtxfg-0.4.1-dx12-vulkan') delete result.content.presets;
      if(!supportsDelta6 && delta6(result.content)) delete result.content.presets;
      if(!mfg171 && newMfg(result.content.presets)) delete result.content.presets;
      if (!creatorLinks) delete result.content.links;
      if (!supportsAuthorName) delete result.content.authorName;
      if (!mfg172 && result.content.presets?.profile === 'rtxmfg_universal_133') {
        for (const part of ['values','defaults']) delete result.content.presets[part].rtx_xemfg_route;
        if (!Object.keys(result.content.presets.values).length) delete result.content.presets;
      }
      if(!supportsEncore240 && encore240(result.content.presets)) delete result.content.presets;
      if (!supportsEncore270 && result.content.presets?.profile === 'rtx_encore_json_v4') {
        for (const part of ['values','defaults']) delete result.content.presets[part].rrPerformance;
        if (!Object.keys(result.content.presets.values).length) delete result.content.presets;
      }
      if(unsupportedPreset(result.content)) delete result.content.presets;
      if(headers['x-rtxfg-anr']!=='1' && result.content.scheme==='anr-fg') delete result.content.presets;
      if(crossStore && requested) {
        need(games.resolve(requested)===games.resolve(row.game),'game_mismatch');
        result.content.game={id:requested,name:games.describe(requested).name};
        // A custom ID is a hash of its exact name; keep its original public label.
        if(requested.startsWith('custom:')) result.content.game.name=games.label(requested);
      }
      if(!crossStore){delete result.content.platform;delete result.content.edition;}
      if(!['8','9','10','11','12','13','14','15','16'].includes(feedback)) result.content.notes=legacyNotes(result.content.notes);
      return result;
    };
    if (method === 'GET' && route === '/v1/me') { need(user,'login_required',401); return { id:user.id, admin:user.admin, expiresAt:user.expires }; }
    if (method === 'POST' && route === '/v1/auth/logout') { exact(body,[]); auth.logout(headers.authorization); return { ok:true }; }
    if (method === 'GET' && route === '/v1/recipes') {
      const game = gameId(url.searchParams.get('game'));
      const offset = Number(url.searchParams.get('offset') || 0);
      need(Number.isSafeInteger(offset) && offset>=0 && offset<=10000, 'invalid_page');
      const mine = url.searchParams.get('mine')==='1';
      const reported=url.searchParams.get('reported')==='1';
      need(!(mine && reported),'invalid_filter');
      need(!(mine || reported) || user,'login_required',401);
      const group=crossStore?games.ids(game):[game],scope=` WHERE r.game IN (${group.map(()=>'?')})`;
      // A legacy client would silently apply only the base patch. Filter before pagination.
      const where = scope+kitVisibilitySql(supportsKit)+(mine ? " AND r.author=? AND r.status!='deleted'" : reported ? " AND r.status!='deleted' AND EXISTS(SELECT 1 FROM reports p WHERE p.recipe=r.id AND p.user=? AND p.active=1)" : " AND r.status='visible' AND author.blocked=0");
      const args = mine || reported ? [...group,user.id] : group;
      const sort = url.searchParams.get('sort') || 'likes';
      const orders = { likes:'likes DESC,updated DESC,id', updated:'updated DESC,id', downloads:'downloads DESC,updated DESC,id' };
      need(Object.hasOwn(orders,sort),'invalid_sort');
      const rows = db.prepare('SELECT * FROM ('+selectRecipes+where+') ORDER BY '+orders[sort]+' LIMIT 25 OFFSET ?').all(...args,offset);
      const count = db.prepare('SELECT COUNT(*) count FROM recipes r JOIN users author ON author.id=r.author'+where).get(...args).count;
      return { items: rows.slice(0,24).map(row=>card(row,game)), total:Number(count), nextOffset:rows.length>24?offset+24:null };
    }
    if (method === 'GET' && route === '/v1/games') {
      if(crossStore)return {items:games.search(url.searchParams.get('q') || '',false,supportsKit)};
      const q = text(url.searchParams.get('q') || '',120);
      need(q.length>=2,'query_too_short');
      const escaped = q.replace(/[\\%_]/g, c=>'\\'+c);
      const rows = db.prepare(`SELECT r.game id,json_extract(r.content,'$.game.name') name,COUNT(*) recipes
        FROM recipes r JOIN users u ON u.id=r.author WHERE r.status='visible' AND u.blocked=0 ${kitVisibilitySql(supportsKit)}
        AND json_extract(r.content,'$.game.name') LIKE ? ESCAPE '\\' GROUP BY r.game ORDER BY recipes DESC LIMIT 20`).all('%'+escaped+'%');
      return { items:rows };
    }
    const match = /^\/v1\/recipes\/([a-f0-9-]{36})(?:\/(like|vote|report))?$/.exec(route);
    if (method === 'GET' && match && !match[2]) {
      const row=lookup(match[1]);
      need(row && row.status!=='deleted' && (row.status==='visible' || row.author===user?.id || user?.admin),'not_found',404);
      need(!db.prepare('SELECT blocked FROM users WHERE id=?').get(row.author).blocked || user?.admin,'not_found',404);
      checkKit(JSON.parse(row.content));
      return card(row);
    }
    if (user && method!=='GET') limit(db,'write:'+user.id,t,60,30);
    if (method === 'POST' && route === '/v1/recipes') {
      exact(body,['submission','content']); need(uuid(body.submission),'invalid_submission');
      const content = recipe(body.content), encoded=JSON.stringify(content);
      checkKit(content);
      return transaction(db,()=>{
        const old=db.prepare('SELECT id,content,status FROM recipes WHERE author=? AND submission=?').get(user.id,body.submission);
        if(old) { need(old.content===encoded && old.status!=='deleted','submission_conflict',409); return card(lookup(old.id)); }
        const group=games.ids(content.game.id);
        const count=db.prepare(`SELECT COUNT(*) count FROM recipes WHERE author=? AND game IN (${group.map(()=>'?')}) AND status!='deleted'`).get(user.id,...group).count;
        need(count<5,'five_recipes_per_game',409);
        const id=randomUUID();
        db.prepare('INSERT INTO recipes(id,author,game,content,updated,submission,created) VALUES(?,?,?,?,?,?,?)').run(id,user.id,content.game.id,encoded,t,body.submission,t);
        return card(lookup(id));
      });
    }
    if (match && method!=='GET') return transaction(db,()=>{
      const row=lookup(match[1]); need(row && row.status!=='deleted','not_found',404);
      checkKit(JSON.parse(row.content));
      if (['like','vote'].includes(match[2]) && method==='PUT') {
        if(match[2]==='like') { exact(body,['revision','liked']); need(typeof body.liked==='boolean','invalid_like'); }
        else { exact(body,['revision','value']); need([-1,0,1].includes(body.value),'invalid_vote'); }
        need(row.status==='visible' && !db.prepare('SELECT blocked FROM users WHERE id=?').get(row.author).blocked,'not_found',404);
        need(row.author!==user.id,'own_recipe_like'); need(row.revision===body.revision,'revision_changed',409);
        const value=match[2]==='like'?(body.liked?1:0):body.value;
        db.prepare('DELETE FROM likes WHERE recipe=? AND revision=? AND user=?').run(row.id,row.revision,user.id);
        if(match[2]==='vote' || body.liked) db.prepare('DELETE FROM dislikes WHERE recipe=? AND revision=? AND user=?').run(row.id,row.revision,user.id);
        if(value) db.prepare(`INSERT INTO ${value===1?'likes':'dislikes'} VALUES(?,?,?)`).run(row.id,row.revision,user.id);
        return card(lookup(row.id));
      }
      if (match[2]==='report' && ['PUT','DELETE'].includes(method)) {
        need(row.author!==user.id,'own_recipe_report');
        if(method==='DELETE') {
          exact(body,[]);
          db.prepare('UPDATE reports SET active=0 WHERE recipe=? AND user=?').run(row.id,user.id);
        } else {
          exact(body,['reason']); const reason=text(body.reason,200);
          const old=db.prepare('SELECT * FROM reports WHERE recipe=? AND user=?').get(row.id,user.id);
          need(row.status==='visible' || old?.active,'not_found',404);
          need(!old || old.reviewed_revision<row.revision,'report_reviewed',409);
          db.prepare(`INSERT INTO reports(recipe,user,reason,created) VALUES(?,?,?,?)
            ON CONFLICT(recipe,user) DO UPDATE SET reason=excluded.reason,created=excluded.created,active=1`).run(row.id,user.id,reason,t);
          const count=db.prepare('SELECT COUNT(*) n FROM reports p JOIN users u ON u.id=p.user WHERE p.recipe=? AND p.active=1 AND u.blocked=0 AND p.user!=?').get(row.id,row.author).n;
          if(row.status==='visible' && count>=3) {
            db.prepare("UPDATE recipes SET status='hidden' WHERE id=?").run(row.id);
            db.prepare("INSERT INTO audit(actor,action,target,created) VALUES('system','report_threshold_hide',?,?)").run(row.id,t);
          }
        }
        return ['3','4','5','6','7','8','9','10','11','12','13','14','15','16'].includes(feedback) ? card(lookup(row.id)) : {ok:true};
      }
      need(!match[2],'not_found',404); need(row.author===user.id,'not_owner',403);
      if(method==='DELETE') {
        exact(body,['revision']); need(row.revision===body.revision,'revision_changed',409);
        deleteRecipe(db,row.id,t);
        return { ok:true };
      }
      need(method==='PUT','not_found',404); exact(body,['revision','content']);
      need(row.revision===body.revision,'revision_changed',409);
      const content=recipe(body.content); need(games.resolve(content.game.id)===games.resolve(row.game),'game_cannot_change');
      checkKit(content);
      const original=JSON.parse(row.content);content.game=original.game;
      if (!creatorLinks && original.links) content.links = original.links;
      if (!supportsAuthorName && original.authorName) content.authorName = original.authorName;
      if (!supportsEncore270 && original.scheme === content.scheme && original.patchVersion === content.patchVersion
          && original.presets?.profile === 'rtx_encore_json_v4' && Object.hasOwn(original.presets.values,'rrPerformance')) {
        content.presets ??= structuredClone(original.presets);
        for (const part of ['values','defaults']) content.presets[part].rrPerformance = original.presets[part].rrPerformance;
      }
      if (!mfg172 && original.scheme === content.scheme && original.patchVersion === content.patchVersion
          && original.presets?.profile === 'rtxmfg_universal_133') {
        for (const part of ['values','defaults']) {
          if (Object.hasOwn(original.presets[part], 'rtx_xemfg_route')) {
            content.presets ??= structuredClone(original.presets);
            content.presets[part].rtx_xemfg_route = original.presets[part].rtx_xemfg_route;
          }
        }
      }
      if(unsupportedPreset(original) && original.scheme===content.scheme && original.patchVersion===content.patchVersion) content.presets=original.presets;
      if(!delta041 && original.scheme==='rtxfg-0.4.1-dx12-vulkan' && original.scheme===content.scheme && original.patchVersion===content.patchVersion && original.presets) content.presets=original.presets;
      if(!supportsDelta6 && delta6(original) && original.scheme===content.scheme && original.patchVersion===content.patchVersion) content.presets=original.presets;
      if(!mfg171 && newMfg(original.presets) && original.scheme===content.scheme && original.patchVersion===content.patchVersion) content.presets=original.presets;
      if(!supportsEncore240 && encore240(original.presets) && original.scheme===content.scheme && original.patchVersion===content.patchVersion) content.presets=original.presets;
      if(headers['x-rtxfg-anr']!=='1' && original.scheme==='anr-fg' && original.scheme===content.scheme && original.patchVersion===content.patchVersion) content.presets=original.presets;
      // Old clients only received a bounded excerpt. Never overwrite the full text
      // with that excerpt, or silently erase its unseen remainder during edits.
      if(!['8','9','10','11','12','13','14','15','16'].includes(feedback) && [...original.notes].length>500) {
        need(content.notes===legacyNotes(original.notes),'long_notes_require_update',409);
        content.notes=original.notes;
      }
      // Legacy editors never saw this extension. Preserve it for metadata-only
      // edits; a change of patch/project drops it instead of mixing protocols.
      if(!['6','7','8','9','10','11','12','13','14','15','16'].includes(feedback) && original.presets && original.scheme===content.scheme && original.patchVersion===content.patchVersion)content.presets=original.presets;
      if(!['9','10','11','12','13','14','15','16'].includes(feedback) && original.presets?.profile==='upstream041' && original.scheme===content.scheme && original.patchVersion===content.patchVersion)content.presets=original.presets;
      if(!['10','11','12','13','14','15','16'].includes(feedback) && original.scheme==='mfg-unlocker-1.6.1-compat' && original.presets && original.scheme===content.scheme && original.patchVersion===content.patchVersion)content.presets=original.presets;
      if(!['7','8','9','10','11','12','13','14','15','16'].includes(feedback) && original.runtimes && original.scheme===content.scheme && original.patchVersion===content.patchVersion)content.runtimes=original.runtimes;
      if(!['11','12','13','14','15','16'].includes(feedback) && newEncore(original.presets) && original.scheme===content.scheme && original.patchVersion===content.patchVersion)content.presets=original.presets;
      if(!['12','13','14','15','16'].includes(feedback) && encore153(original.presets) && original.scheme===content.scheme && original.patchVersion===content.patchVersion)content.presets=original.presets;
      if(feedback!=='16' && original.scheme===content.scheme && original.patchVersion===content.patchVersion && encore230(original.presets)) content.presets=original.presets;
      if(!['15','16'].includes(feedback) && original.scheme===content.scheme && original.patchVersion===content.patchVersion && encore220(original.presets)) content.presets=original.presets;
      if(!['14','15','16'].includes(feedback) && original.scheme===content.scheme && original.patchVersion===content.patchVersion && encore210(original.presets)) content.presets=original.presets;
      if(!['13','14','15','16'].includes(feedback) && original.scheme===content.scheme && original.patchVersion===content.patchVersion) {
        if(encore200(original.presets)) content.presets=original.presets;
        if(addedFg(original.runtimes)) content.runtimes=original.runtimes;
      }
      if((!nativeSL || !privateSL) && original.scheme===content.scheme && original.patchVersion===content.patchVersion){
        const hidden=original.runtimes?.components.filter(c=>!visibleSL(c));
        if(hidden?.length){
          const components=(content.runtimes?.components || []).filter(visibleSL);
          content.runtimes={schema:1,components:[...components,...hidden]};
        }
      }
      if(!crossStore)for(const field of ['platform','edition'])if(original[field])content[field]=original[field];
      db.prepare('UPDATE recipes SET content=?,revision=revision+1,updated=? WHERE id=?').run(JSON.stringify(content),t,row.id);
      // Feedback belongs to the shared setup across edits. Keep the revision guard
      // for stale writes, while moving the current votes atomically with the edit.
      for (const table of ['likes','dislikes']) db.prepare(`UPDATE ${table} SET revision=? WHERE recipe=? AND revision=?`).run(row.revision+1,row.id,row.revision);
      return card(lookup(row.id));
    });
    if (route.startsWith('/v1/admin')) {
      need(user?.admin,'admin_required',403);
      if(method==='GET' && route==='/v1/admin/games')return {items:games.search(url.searchParams.get('q') || '',true),...games.history()};
      if(method==='GET' && route==='/v1/admin/game-associations/preview')return games.preview(url.searchParams.get('source'),url.searchParams.get('target'));
      if(method==='POST' && route==='/v1/admin/game-associations')return games.merge(body,user.id,t);
      if(method==='POST' && route==='/v1/admin/game-associations/undo')return games.undo(body,user.id,t);
      if(method==='GET' && route==='/v1/admin/mail-health') return options.mailHealth?.() || {ok:false,state:'not_configured'};
      if(method==='GET' && route==='/v1/admin/recipes') {
        const offset=Number(url.searchParams.get('offset')||0), filter=url.searchParams.get('filter')||'all';
        const query=text(url.searchParams.get('q')||'',120,true);
        need(Number.isSafeInteger(offset) && offset>=0 && offset<=10000,'invalid_page');
        need(['all','visible','hidden','reported','duplicates'].includes(filter),'invalid_filter');
        // Suspected duplicates share the game, patch, sorted loaders, API and GPU requirements.
        // Notes may differ: show candidates for review, never delete them automatically.
        const cte=`WITH candidates AS (${selectRecipes} WHERE r.status!='deleted'), keyed AS (
          SELECT *,json_array(COALESCE((SELECT canonical FROM game_keys WHERE id=c.game),game),json_extract(content,'$.platform'),json_extract(content,'$.edition'),json_extract(content,'$.scheme'),json_extract(content,'$.patchVersion'),
          (SELECT json_group_array(value) FROM (SELECT value FROM json_each(json_extract(c.content,'$.entries')) ORDER BY value)),
          json_extract(content,'$.renderer'),json_extract(content,'$.gpuAlias'),json_extract(content,'$.neuralRuntime'),
          lower(replace(json_extract(content,'$.gpuModel'),' ','')),json_extract(content,'$.driver'),json_extract(content,'$.presets.values'),json_extract(content,'$.runtimes')) duplicateKey
          FROM candidates c), reviewed AS (SELECT *,COUNT(*) OVER(PARTITION BY duplicateKey) duplicateCount,
          (SELECT COUNT(*) FROM reports p JOIN users u ON u.id=p.user WHERE p.recipe=k.id AND p.active=1 AND u.blocked=0) reports FROM keyed k)`;
        const clauses=[],args=[];
        if(['visible','hidden'].includes(filter)) {clauses.push('status=?');args.push(filter);}
        if(filter==='reported')clauses.push('reports>0');
        if(filter==='duplicates')clauses.push('duplicateCount>1');
        if(query) {clauses.push("(json_extract(content,'$.game.name') LIKE ? ESCAPE '\\' OR json_extract(content,'$.title') LIKE ? ESCAPE '\\' OR game=?)");const pattern='%'+query.replace(/[\\%_]/g,c=>'\\'+c)+'%';args.push(pattern,pattern,query);}
        const where=clauses.length?' WHERE '+clauses.join(' AND '):'';
        const total=Number(db.prepare(cte+' SELECT COUNT(*) n FROM reviewed'+where).get(...args).n);
        const rows=db.prepare(cte+' SELECT * FROM reviewed'+where+' ORDER BY updated DESC,id LIMIT 25 OFFSET ?').all(...args,offset);
        return {items:rows.slice(0,24).map(r=>({...publicRecipe(db,r,user,true),reports:Number(r.reports),duplicateCount:Number(r.duplicateCount),authorBlocked:!!db.prepare('SELECT blocked FROM users WHERE id=?').get(r.author).blocked,reasons:db.prepare('SELECT reason FROM reports p JOIN users u ON u.id=p.user WHERE p.recipe=? AND p.active=1 AND u.blocked=0').all(r.id).map(v=>v.reason)})),total,nextOffset:rows.length>24?offset+24:null};
      }
      if(method==='GET' && route==='/v1/admin/reports') {
        const rows=db.prepare(`SELECT r.*,COUNT(p.user) reports FROM recipes r JOIN reports p ON p.recipe=r.id
          JOIN users u ON u.id=p.user WHERE r.status!='deleted' AND p.active=1 AND u.blocked=0 GROUP BY r.id ORDER BY MAX(p.created) DESC LIMIT 100`).all();
        return { items:rows.map(r=>({...publicRecipe(db,r,user),reports:Number(r.reports),reasons:db.prepare('SELECT reason FROM reports WHERE recipe=? AND active=1').all(r.id).map(v=>v.reason)})) };
      }
      if(method==='POST' && route==='/v1/admin/moderate') {
        exact(body,['id','action','revision']); need(uuid(body.id),'invalid_id');
        need(['hide','restore','delete','block_author','unblock_author'].includes(body.action),'invalid_action');
        return transaction(db,()=>{
          const row=lookup(body.id); need(row && row.status!=='deleted','not_found',404);
          if(body.action==='delete' || body.revision!==undefined)need(body.revision===row.revision,'revision_changed',409);
          if(body.action==='delete') deleteRecipe(db,row.id,t);
          else if(body.action==='block_author' || body.action==='unblock_author') {
            need(row.author!==user.id,'cannot_block_self');
            db.prepare('UPDATE users SET blocked=? WHERE id=?').run(body.action==='block_author'?1:0,row.author);
            db.prepare('DELETE FROM sessions WHERE user=?').run(row.author);
          } else {
            db.prepare('UPDATE recipes SET status=? WHERE id=?').run(body.action==='hide'?'hidden':'visible',row.id);
            if(body.action==='restore') db.prepare('UPDATE reports SET active=0,reviewed_revision=? WHERE recipe=?').run(row.revision,row.id);
          }
          db.prepare('INSERT INTO audit(actor,action,target,created) VALUES(?,?,?,?)').run(user.id,body.action,row.id,t);
          return { ok:true };
        });
      }
    }
    throw new ApiError('not_found',404);
  };
}
