import { randomUUID } from 'node:crypto';
import {requiredRenoTier} from './renodx.mjs';
import {presetMetadata} from './presets.mjs';
import { ApiError, exact, need, recipe, gameId, text, uuid, legacyNotes, NOTES_LIMIT, creatorLinks as validateLinks } from './contracts.mjs';
import { hasYanyunKit } from './runtimes.mjs';
import { authService } from './auth.mjs';
import {reviewReader} from './review.mjs';
import { gameDirectory } from './games.mjs';
import { discoverReader } from './discover.mjs';
import { gameIcons } from './game-icons.mjs';
import { feedReader, publicIndex, trafficLimit } from './feed.mjs';
import { cleanExpired, limit, transaction, selectRecipes, publicRecipe, deleteRecipe } from './store.mjs';

// Stored as a stable single-byte index. Only accept bundled avatars.
const AVATAR_COUNT = 148;

export function createApi(db, options) {
  const now = options.now || (() => Math.floor(Date.now()/1000));
  const auth = authService(db, { ...options, now });
  const games=gameDirectory(db,options.games || []);
  const refresh=games.refresh;
  const publish=operation=>transaction(db,()=>{
    const result=operation();
    refresh();
    return result;
  });
  const index=publicIndex(db,65536,refresh);
  const feed=feedReader(db,index);
  const discover=discoverReader(db,games,publicIndex(db,1024*1024,refresh));
  const icons=gameIcons(db);
  // Small, fixed upper bound even if there are more distinct networks than
  // available slots. Avoid creating a new persistent row for every unknown IP.
  const burst=(size,maximum)=>{
    const spill=new Uint16Array(4096);
    let minute=-1;
    return trafficLimit((id,t)=>{
      if(minute!==Math.floor(t/60)) {minute=Math.floor(t/60);spill.fill(0);}
      const slot=parseInt(id.slice(0,3),16);
      need(spill[slot]<maximum,'rate_limited',429);
      spill[slot]++;
    },size,maximum);
  };
  const browsing=burst(16384,360), signIn=burst(4096,240), writes=burst(8192,180);
  let nextCleanup = 0;
  const readRecipe=db.prepare(selectRecipes + ' WHERE r.id=?');
  const lookup=id=>readRecipe.get(id);
  const review=reviewReader(db,lookup);
  const avatarOf = db.prepare('SELECT avatar FROM user_avatars WHERE user=?');
  const nameOf = db.prepare('SELECT nickname FROM user_nicknames WHERE user=?');
  const linksOf = db.prepare('SELECT revision,links FROM user_links WHERE user=?');
  function profiles(user) {
    const row=linksOf.get(user);
    return {user,revision:row?.revision ?? 0,links:row ? JSON.parse(row.links) : {}};
  }
  // Older clients stored homepages per post. Only the owner may preview these
  // suggestions, never bind automatically or undo a deliberate unlink.
  const recentLinks=db.prepare(`SELECT json_extract(content,'$.links') links FROM recipes
    WHERE author=? AND status='visible' ORDER BY updated DESC,id LIMIT 128`);
  function suggestedLinks(user) {
    const choices={bilibili:new Set(),douyin:new Set(),heybox:new Set()};
    for(const row of recentLinks.iterate(user)) {
      if(!row.links) continue;
      if(typeof row.links!=='string'|| !row.links.startsWith('{'))continue;
      const links=JSON.parse(row.links);
      for(const key of Object.keys(choices)) {
        if(!links?.[key]) continue;
        try {
          const value=validateLinks({[key]:links[key]})[key];
          if(value) choices[key].add(value);
        } catch(error) {
          if(!(error instanceof ApiError)) throw error;
        }
      }
    }
    return Object.fromEntries(Object.entries(choices)
      .filter(([,urls])=>urls.size===1).map(([key,urls])=>[key,urls.values().next().value]));
  }
  const saveProfiles=db.prepare(`INSERT INTO user_links(user,revision,links) VALUES(?,1,?)
    ON CONFLICT(user) DO UPDATE SET links=excluded.links,revision=revision+1`);
  return async ({ method, url, headers = {}, body = {}, ip = 'local' }) => {
    const t = now(), route = url.pathname;
    if (method === 'GET' && route === '/v1/health') return { ok:true, protocol:1 };
    if (method === 'GET' && route === '/v1/health/mail') {
      need(options.mailHealth?.().ok,'mail_unavailable',503);
      return {ok:true};
    }
    const throttle=method==='GET'?browsing:route.startsWith('/v1/auth/')?signIn:writes;
    throttle(auth.fingerprint(ip),t);
    if (t>=nextCleanup) {
      nextCleanup=t+2;
      if(!cleanExpired(db,t))nextCleanup=t+3600;
    }
    if (method==='GET' && route==='/v1/discover') return discover(url,t);
    if (method==='GET' && route==='/v1/discover/icons') return icons.read(url.searchParams.get('ids'));
    if (method === 'GET' && route === '/v1/capabilities') return { discover:1, gameIcons:1, optiAccel:1, opti01017:1, opti01019:1, mfg180:1, mfgAsi:1, mfg182:1, renoDx:1, renoDx21:1, playerCards:2, playerProfile:1, profileLinks:1, avatarCount:AVATAR_COUNT, presets:1, runtimes:1, dlssg041:1, delta041:1, delta6:1, mfg161:1, mfg171:1, mfg172:1, creatorLinks:1, authorName:1, encore150:1, encore153:1, encore200:1, encore210:1, encore220:1, encore230:1, pipo042:1, encore240:1, encore250:1, encore270:1, encore280:1, nativeStreamline:1, yanyunNr:1, recipeInstalls:1, anr:1, notesLimit:NOTES_LIMIT };
    if (method === 'GET' && route === '/v1/preset-metadata') return presetMetadata();
    if (method === 'POST' && route === '/v1/auth/code') return auth.request(body,ip);
    if (method === 'POST' && route === '/v1/auth/verify') return auth.verify(body,ip);
    const install = /^\/v1\/recipes\/([a-f0-9-]{36})\/installs$/.exec(route);
    if (method === 'POST' && install) {
      exact(body,['operation']);
      need(uuid(body.operation),'invalid_operation');
      const id = install[1];
      // An ACK may be lost. A retry for an existing receipt is already
      // protected by the request budget and must not consume a second install.
      games.recordInstall(id,body.operation,()=>limit(db,'install:'+auth.fingerprint(ip),t,60,30));
      return {ok:true};
    }
    const user = auth.user(headers.authorization, method!=='GET');
    // Older test clients reject unknown JSON fields. Opt in to the feedback extension.
    const supportsInstalls = headers['x-rtxfg-recipe-installs'] === '1';
    // Old managers reject unknown JSON fields. Reuse Accept, without adding a proxy header.
    const accepted = (headers.accept || '').split(',').map(s=>s.trim());
    const cardsV2 = accepted.includes('application/vnd.rtxfg.cards-v2+json');
    const profileV1 = accepted.includes('application/vnd.rtxfg.profile-v1+json');
    const linksV1 = accepted.includes('application/vnd.rtxfg.links-v1+json');
    const pascal = accepted.includes('application/vnd.rtxfg.pascal-v1+json');
    const hideAlias = alias => (!cardsV2 && alias.startsWith('NVIDIA ')) ||
      (!pascal && /^NVIDIA P10[246]-/.test(alias));
    const profile = id => ({avatar:avatarOf.get(id)?.avatar ?? 0, nickname:nameOf.get(id)?.nickname ?? '',
      ...(linksV1 ? {linkedProfiles:profiles(id)} : {})});
    const feedback=headers['x-rtxfg-feedback'];
    const supportsKit = feedback === '16' && headers['x-rtxfg-yanyun-nr'] === '1';
    const renoTier = feedback!=='16' || headers['x-rtxfg-renodx']!=='1' ? 0 :
      headers['x-rtxfg-renodx-21']!=='1' ? 1 :
      !accepted.includes('application/vnd.rtxfg.mfg-asi-v1+json') ? 2 :
      accepted.includes('application/vnd.rtxfg.mfg182-v1+json') ? 4 : 3;
    const checkCompatibility = content => need((supportsKit || !hasYanyunKit(content.runtimes)) &&
      requiredRenoTier(content)<=renoTier,'client_update_required',409);
    const delta041=headers['x-rtxfg-delta041']==='1';
    const supportsDelta6=headers['x-rtxfg-delta6']==='1';
    const delta6=content=>content.scheme==='rtxfg-0.4.1-dx12-vulkan' && content.presets
      && ['values','defaults'].some(part=>Number(content.presets[part]?.max_generated_frames)>3);
    const mfg171=headers['x-rtxfg-mfg171']==='1';
    const creatorLinks = headers['x-rtxfg-creator-links'] === '1';
    const supportsAuthorName = headers['x-rtxfg-author-name'] === '1';
    const mfg172 = headers['x-rtxfg-mfg172'] === '1';
    const supportsEncore240=headers['x-rtxfg-encore240']==='1';
    const supportsEncore280=accepted.includes('application/vnd.rtxfg.encore280+json');
    const hiddenEncoreKeys = [
      ...(headers['x-rtxfg-encore270']==='1' ? [] : ['rrPerformance']),
      ...(supportsEncore280 ? [] : ['fgFlowScale','dlssgQuickWarmup','smoothMotionLowLatency']),
    ];
    const pipo045 = accepted.includes('application/vnd.rtxfg.pipo045+json');
    const opti01016 = accepted.includes('application/vnd.rtxfg.opti01016+json');
    const opti01017 = accepted.includes('application/vnd.rtxfg.opti01017+json');
    const opti01019 = accepted.includes('application/vnd.rtxfg.opti01019+json');
    const hiddenPresetKeys = profile => {
      if (profile === 'rtx_encore_json_v4') return hiddenEncoreKeys;
      if (profile === 'optiscaler_nr_ini' && !opti01019)
        return ['opti_mfg_unlock','opti_mfg_device','ampere_mfg_mode','ampere_mfg_frames','opti_dlssg_ratio'];
      return [];
    };
    const mfg180 = accepted.includes('application/vnd.rtxfg.mfg180+json');
    const maxOffset = accepted.includes('application/vnd.rtxfg.long-feed+json') ? 1_000_000 : 10_000;
    const unsupportedSm86 = presets => !['9','10','11','12','13','14','15','16'].includes(feedback)
      && ['upstream041','upstream043'].includes(presets?.profile);
    const unsupportedPreset = content => content.presets && (
      content.scheme==='rtx40mfg-1.3.3-hf2' && !mfg180
        && ['rtx_dynamic_max','rtx_xemfg_block_hudless'].some(key=>Object.hasOwn(content.presets.values,key))
      || content.scheme==='pipo-sm86-10' && headers['x-rtxfg-pipo042']!=='1'
      || content.scheme==='pipo-sm86-10' && !pipo045 && content.presets.profile==='upstream043'
      || content.scheme==='optiscaler-nr-presr-mfg' && headers['x-rtxfg-optiscaler-nr']!=='1'
      || content.scheme==='optiscaler-nr-presr-mfg' && !opti01016
        && Object.keys(content.presets.values).some(k=>/^nr_pass[23]_/.test(k))
      || content.scheme==='optiscaler-nr-presr-mfg' && headers['x-rtxfg-optiscaler-01010']!=='1'
        && ['nr_reapply_2','nr_reapply_3','ampere_fg_kernel','xe_dynamic','xe_protect_ui'].some(k=>Object.hasOwn(content.presets.values,k))
      || content.presets.profile==='rtx_encore_json_v4' && headers['x-rtxfg-encore250']!=='1'
        && ['values','defaults'].some(part=>content.presets[part]?.dlssWithoutGameDlssEngine==='mwsr')
      || content.presets.profile==='rtx_encore_json_v4' && !supportsEncore280
        && ['values','defaults'].some(part=>['mwsr-quality','sgsr'].includes(content.presets[part]?.dlssWithoutGameDlssEngine))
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
    const optiAccel = accepted.includes('application/vnd.rtxfg.opti-accel-v1+json');
    const gameIconsV1 = accepted.includes('application/vnd.rtxfg.game-icons-v1+json');
    const visibleSL = c => (c.kind!=='streamline' || nativeSL) && (c.kind!=='optiscaler-sl' || privateSL)
      && (c.kind!=='optiscaler-srrr' || optiAccel && (c.packageVersion==='0.10.11'
          || c.packageVersion==='0.10.16' && opti01016 || c.packageVersion==='0.10.17' && opti01017
          || c.packageVersion==='0.10.19' && opti01019));
    const addedFg=r=>r?.components.some(c=>c.kind==='encorefg');
    const crossStore=['4','5','6','7','8','9','10','11','12','13','14','15','16'].includes(feedback);
    const context=url.searchParams.get('game');
    let displayGame;
    const card = (row,requested=context) => {
      const result=publicRecipe(db,row,user,['2','3','4','5','6','7','8','9','10','11','12','13','14','15','16'].includes(feedback),['3','4','5','6','7','8','9','10','11','12','13','14','15','16'].includes(feedback),['5','6','7','8','9','10','11','12','13','14','15','16'].includes(feedback));
      if (supportsInstalls) result.downloads = Number(row.downloads);
      if (result.mine && gameIconsV1 && icons.has(row.id)) result.ownGameIcon=true;
      if (cardsV2) result.avatar = row.avatar;
      else {
        delete result.content.cpuModel;
        delete result.content.subtitle;
      }
      // Old apps reject the entire page on an unrecognized model.
      if (hideAlias(result.content.gpuAlias)) result.content.gpuAlias = 'unknown';
      if(!['6','7','8','9','10','11','12','13','14','15','16'].includes(feedback)) delete result.content.presets;
      if(!['7','8','9','10','11','12','13','14','15','16'].includes(feedback)) delete result.content.runtimes;
      // An explicit empty inventory means the author chose no runtimes.
      // Omission has different semantics for old Encore cards (auto-complete).
      if(result.content.runtimes?.components.length){
        result.content.runtimes.components=result.content.runtimes.components.filter(visibleSL);
        if(!result.content.runtimes.components.length)delete result.content.runtimes;
      }
      if(unsupportedSm86(result.content.presets)) delete result.content.presets;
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
      // Overlay the account credit at read time. Old signatures, likes,
      // submission keys, revision numbers and timestamps stay intact.
      if (!supportsAuthorName) delete result.content.authorName;
      else if (row.nickname) {
        // Only the owner can recover a previous byline when clearing a
        // nickname in another window while this post is being edited.
        if (profileV1 && result.mine) result.ownSignature=result.content.authorName ?? '';
        result.content.authorName=row.nickname;
      }
      if (!mfg172 && result.content.presets?.profile === 'rtxmfg_universal_133') {
        for (const part of ['values','defaults']) delete result.content.presets[part].rtx_xemfg_route;
        if (!Object.keys(result.content.presets.values).length) delete result.content.presets;
      }
      if(!supportsEncore240 && encore240(result.content.presets)) delete result.content.presets;
      const hidden = hiddenPresetKeys(result.content.presets?.profile);
      if (hidden.length) {
        for (const part of ['values','defaults']) for (const key of hidden) delete result.content.presets[part][key];
        if (!Object.keys(result.content.presets.values).length) delete result.content.presets;
      }
      if(unsupportedPreset(result.content)) delete result.content.presets;
      if(headers['x-rtxfg-anr']!=='1' && result.content.scheme==='anr-fg') delete result.content.presets;
      if(crossStore && requested) {
        need(requested===row.game || games.resolve(requested)===games.resolve(row.game),'game_mismatch');
        // All cards on this page share one requested group. A custom ID is a hash of its exact name.
        if (displayGame?.id !== requested) {
          const name=games.displayName(requested);
          displayGame={id:requested,name:name===requested && row.game===requested?result.content.game.name:name};
        }
        result.content.game={...displayGame};
      }
      if(!crossStore){delete result.content.platform;delete result.content.edition;}
      if(!['8','9','10','11','12','13','14','15','16'].includes(feedback)) result.content.notes=legacyNotes(result.content.notes);
      return result;
    };
    if (method === 'GET' && route === '/v1/me') { need(user,'login_required',401); return { id:user.id, admin:user.admin, expiresAt:user.expires }; }
    if (method === 'GET' && route === '/v1/me/profile') {
      need(user,'login_required',401);
      return profile(user.id);
    }
    if (method==='GET' && route==='/v1/me/links') {
      need(user,'login_required',401);
      const current=profiles(user.id);
      if(current.revision===0 && url.searchParams.get('history')==='1')
        current.suggestions=suggestedLinks(user.id);
      return current;
    }
    if (method === 'GET' && route === '/v1/me/avatar') {
      need(user,'login_required',401);
      return {avatar:avatarOf.get(user.id)?.avatar ?? 0};
    }
    if (method === 'POST' && route === '/v1/auth/logout') { exact(body,[]); auth.logout(headers.authorization); return { ok:true }; }
    if (method === 'GET' && route === '/v1/recipes') {
      const game = gameId(url.searchParams.get('game'));
      const offset = Number(url.searchParams.get('offset') || 0);
      need(Number.isSafeInteger(offset) && offset>=0 && offset<=maxOffset, 'invalid_page');
      const mine = url.searchParams.get('mine')==='1';
      const reported=url.searchParams.get('reported')==='1';
      need(!(mine && reported),'invalid_filter');
      need(!(mine || reported) || user,'login_required',401);
      const group=crossStore?games.ids(game):[game];
      const sort = url.searchParams.get('sort') || 'likes';
      const {rows,total,nextOffset}=feed({game,canonical:games.resolve(game),group,sort,offset,mine,reported,user,supportsKit,renoTier,crossStore,t});
      // Do not advertise a cursor which that client would reject on receipt.
      return { items: rows.map(row=>card(row,game)), total,nextOffset:nextOffset>maxOffset ? null : nextOffset,
        ...(cardsV2 && crossStore && offset===0 && group.length<=512 ? {groupKeys:group} : {}),
        ...(linksV1 && user && offset===0 ? {myProfiles:profiles(user.id)} : {}),
        ...(cardsV2 && user ? {myAvatar:avatarOf.get(user.id)?.avatar ?? 0} : {}) };
    }
    if (method === 'GET' && route === '/v1/games') {
      if(crossStore) {
        const q=text(url.searchParams.get('q') || '',120);
        const ids=index(JSON.stringify(['games',q,supportsKit]),t,()=>games.matches(q,false,supportsKit));
        return {items:ids.map(id=>games.describe(id,false,supportsKit,renoTier))};
      }
      const q = text(url.searchParams.get('q') || '',120);
      need(q.length>=2,'query_too_short');
      const escaped = q.replace(/[\\%_]/g, c=>'\\'+c);
      refresh();
      const rows = db.prepare(`SELECT raw id,name,
        SUM(classic - (SELECT count(*) FROM rank_cards c WHERE c.raw=n.raw AND c.gameName=n.name
          AND EXISTS (SELECT 1 FROM rank_reno blocked WHERE blocked.id=c.id))) recipes FROM rank_names n
        WHERE classic>0 AND name LIKE ? ESCAPE '\\' GROUP BY raw HAVING recipes>0 ORDER BY recipes DESC LIMIT 20`).all('%'+escaped+'%');
      return { items:rows };
    }
    const match = /^\/v1\/recipes\/([a-f0-9-]{36})(?:\/(like|vote|report))?$/.exec(route);
    if (method === 'GET' && match && !match[2]) {
      const row=lookup(match[1]);
      need(row && row.status!=='deleted' && (row.status==='visible' || row.author===user?.id || user?.admin),'not_found',404);
      need(!db.prepare('SELECT blocked FROM users WHERE id=?').get(row.author).blocked || user?.admin,'not_found',404);
      checkCompatibility(JSON.parse(row.content));
      return card(row);
    }
    if (user && method!=='GET') limit(db,'write:'+user.id,t,60,30);
    if (method==='PUT' && route==='/v1/me/links') {
      need(user,'login_required',401);
      exact(body,['user','revision','links']);
      // The bearer token always selects the account. The form's owner and
      // revision only guard against account switches and stale devices.
      need(body.user===user.id,'account_changed',409);
      need(Number.isSafeInteger(body.revision) && body.revision>=0,'invalid_revision');
      const keys=['bilibili','douyin','heybox'];
      exact(body.links,keys);
      const links=validateLinks(body.links);
      return transaction(db,()=>{
        const current=profiles(user.id);
        const same=keys.every(key=>links[key]===current.links[key]);
        if (same && (current.revision===body.revision || current.revision===body.revision+1)) return current;
        need(current.revision===body.revision,'links_changed',409);
        saveProfiles.run(user.id,JSON.stringify(links));
        return profiles(user.id);
      });
    }
    if (method==='PUT' && route==='/v1/me/profile') {
      need(user,'login_required',401);
      exact(body,['nickname']);
      const nickname=text(body.nickname,32,true);
      need(!/[\p{Cc}\p{Zl}\p{Zp}\u200B\u200E\u200F\uFEFF@]/u.test(body.nickname)
        && (body.nickname==='' || /[\p{L}\p{N}\p{S}]/u.test(nickname)), 'invalid_nickname');
      if (nickname) db.prepare('INSERT INTO user_nicknames(user,nickname) VALUES(?,?) ON CONFLICT(user) DO UPDATE SET nickname=excluded.nickname').run(user.id,nickname);
      else db.prepare('DELETE FROM user_nicknames WHERE user=?').run(user.id);
      return profile(user.id);
    }
    if (method==='PUT' && route==='/v1/me/avatar') {
      need(user,'login_required',401);
      exact(body,['avatar']);
      need(Number.isInteger(body.avatar) && body.avatar>=0 && body.avatar<=AVATAR_COUNT,'invalid_avatar');
      if (body.avatar===0) db.prepare('DELETE FROM user_avatars WHERE user=?').run(user.id);
      else db.prepare('INSERT INTO user_avatars(user,avatar) VALUES(?,?) ON CONFLICT(user) DO UPDATE SET avatar=excluded.avatar').run(user.id,body.avatar);
      return {avatar:body.avatar};
    }
    if (method === 'POST' && route === '/v1/recipes') {
      exact(body,['submission','content','icon']); need(uuid(body.submission),'invalid_submission');
      const content = recipe(body.content), encoded=JSON.stringify(content);
      checkCompatibility(content);
      return publish(()=>{
        const old=db.prepare('SELECT id,content,status FROM recipes WHERE author=? AND submission=?').get(user.id,body.submission);
        if(old) { need(old.content===encoded && old.status!=='deleted','submission_conflict',409); return card(lookup(old.id)); }
        const group=games.ids(content.game.id);
        const count=db.prepare(`SELECT COUNT(*) count FROM recipes WHERE author=? AND game IN (${group.map(()=>'?')}) AND status!='deleted'`).get(user.id,...group).count;
        need(count<5,'five_recipes_per_game',409);
        const id=randomUUID();
        db.prepare('INSERT INTO recipes(id,author,game,content,updated,submission,created) VALUES(?,?,?,?,?,?,?)').run(id,user.id,content.game.id,encoded,t,body.submission,t);
        icons.save(id,body.icon);
        return card(lookup(id));
      });
    }
    if (match && method!=='GET') return publish(()=>{
      const row=lookup(match[1]); need(row && row.status!=='deleted','not_found',404);
      checkCompatibility(JSON.parse(row.content));
      if (['like','vote'].includes(match[2]) && method==='PUT') {
        if(match[2]==='like') { exact(body,['revision','liked']); need(typeof body.liked==='boolean','invalid_like'); }
        else { exact(body,['revision','value']); need([-1,0,1].includes(body.value),'invalid_vote'); }
        need(row.status==='visible' && !db.prepare('SELECT blocked FROM users WHERE id=?').get(row.author).blocked,'not_found',404);
        need(row.author!==user.id,'own_recipe_like'); need(row.revision===body.revision,'revision_changed',409);
        const value=match[2]==='like'?(body.liked?1:0):body.value;
        games.recordVote(row.id,row.revision,user.id,value,match[2]==='like');
        return card(lookup(row.id));
      }
      if (match[2]==='report' && ['PUT','DELETE'].includes(method)) {
        need(row.author!==user.id,'own_recipe_report');
        const old=db.prepare('SELECT * FROM reports WHERE recipe=? AND user=?').get(row.id,user.id);
        need((row.status==='visible' || old?.active) && !db.prepare('SELECT blocked FROM users WHERE id=?').get(row.author).blocked,'not_found',404);
        if(method==='DELETE') {
          exact(body,[]);
          db.prepare('UPDATE reports SET active=0 WHERE recipe=? AND user=?').run(row.id,user.id);
        } else {
          exact(body,['reason']); const reason=text(body.reason,200);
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
      need(method==='PUT','not_found',404); exact(body,['revision','content','icon']);
      need(row.revision===body.revision,'revision_changed',409);
      const content=recipe(body.content); need(games.resolve(content.game.id)===games.resolve(row.game),'game_cannot_change');
      checkCompatibility(content);
      const original=JSON.parse(row.content);content.game=original.game;
      if (!creatorLinks && original.links) content.links = original.links;
      if (!supportsAuthorName || row.nickname && (!content.authorName || content.authorName===row.nickname)) {
        if (original.authorName) content.authorName = original.authorName;
        else delete content.authorName;
      }
      if (!cardsV2) {
        for (const key of ['cpuModel','subtitle']) if (original[key]) content[key]=original[key];
      }
      if (hideAlias(original.gpuAlias) && content.gpuAlias === 'unknown') content.gpuAlias = original.gpuAlias;
      const hidden = hiddenPresetKeys(original.presets?.profile);
      if (hidden.length && original.scheme === content.scheme && original.patchVersion === content.patchVersion) {
        for (const key of hidden) if (Object.hasOwn(original.presets.values,key)) {
          content.presets ??= structuredClone(original.presets);
          for (const part of ['values','defaults']) content.presets[part][key] = original.presets[part][key];
        }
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
      if(unsupportedSm86(original.presets) && original.scheme===content.scheme && original.patchVersion===content.patchVersion)content.presets=original.presets;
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
      if(original.scheme===content.scheme && original.patchVersion===content.patchVersion){
        const hidden=original.runtimes?.components.filter(c=>!visibleSL(c));
        if(hidden?.length){
          const components=(content.runtimes?.components || []).filter(visibleSL);
          content.runtimes={schema:1,components:[...components,...hidden]};
        } else if(!content.runtimes && original.runtimes?.components.length === 0) {
          content.runtimes=original.runtimes;
        }
      }
      if(!crossStore)for(const field of ['platform','edition'])if(original[field])content[field]=original[field];
      db.prepare('UPDATE recipes SET content=?,revision=revision+1,updated=? WHERE id=?').run(JSON.stringify(content),t,row.id);
      icons.save(row.id,body.icon);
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
      if(method==='GET' && route==='/v1/admin/mail-health') {
        const health = options.mailHealth?.() ?? {ok:false,state:'not_configured'};
        return {...health, quota:auth.mailUsage(),...(options.delivery?{queue:options.delivery.stats()}:{})};
      }
      if(method==='GET' && route==='/v1/admin/recipes') {
        refresh();
        return review(url,user);
      }
      if(method==='GET' && route==='/v1/admin/reports') {
        const rows=db.prepare(`SELECT r.*,h.links linkedProfiles,COUNT(p.user) reports FROM recipes r JOIN reports p ON p.recipe=r.id
          LEFT JOIN user_links h ON h.user=r.author
          JOIN users u ON u.id=p.user WHERE r.status!='deleted' AND p.active=1 AND u.blocked=0 GROUP BY r.id ORDER BY MAX(p.created) DESC LIMIT 100`).all();
        const reasons=db.prepare('SELECT p.reason FROM reports p JOIN users u ON u.id=p.user '+
          'WHERE p.recipe=? AND p.active=1 AND u.blocked=0 ORDER BY p.created DESC');
        return { items:rows.map(r=>({...publicRecipe(db,r,user),reports:Number(r.reports),reasons:reasons.all(r.id).map(v=>v.reason)})) };
      }
      if(method==='POST' && route==='/v1/admin/moderate') {
        exact(body,['id','action','revision']); need(uuid(body.id),'invalid_id');
        need(['hide','restore','delete','block_author','unblock_author'].includes(body.action),'invalid_action');
        return publish(()=>{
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
