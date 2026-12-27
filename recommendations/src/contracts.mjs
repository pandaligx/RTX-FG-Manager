import { createHash } from 'node:crypto';
import { gpuModels } from './gpu-models.mjs';
import { presetSnapshot } from './presets.mjs';
import { hasYanyunKit, runtimeSnapshot } from './runtimes.mjs';

export class ApiError extends Error {
  constructor(code, status = 400) { super(code); this.status = status; }
}
export function need(value, code, status = 400) { if (!value) throw new ApiError(code, status); }
export function exact(value, keys) {
  need(value && typeof value === 'object' && !Array.isArray(value), 'invalid_object');
  need(Object.keys(value).every(k => keys.includes(k)), 'unsupported_field');
}
export function text(value, limit, empty = false) {
  need(typeof value === 'string' && [...value].length <= limit, 'invalid_text');
  const result = value.trim();
  need(empty || result.length > 0, 'empty_text');
  // Public notes are plain text. Files, links and personal paths are never recipes.
  need(!/[\x00-\x08\x0b-\x1f\x7f<>\u202a-\u202e\u2066-\u2069]/u.test(result)
    && !/(?:[a-z]:[\\/]|\\\\|https?:\/\/|\/Users\/|\/home\/)/i.test(result), 'private_or_unsafe_text');
  return result;
}
export function gameId(value) {
  need(typeof value === 'string' && value.length <= 190, 'invalid_game');
  need(/^(?:steam|gog):[1-9]\d{0,11}$/.test(value)
    || /^(?:epic|ea|ubisoft|xbox|battlenet|wegame|hoyo|cube|sonkwo|gog_slug|epic_slug|catalog):[a-z0-9][a-z0-9_.\/-]{0,159}$/.test(value)
    || /^custom:[a-f0-9]{64}$/.test(value), 'invalid_game');
  need(!value.includes('..'), 'invalid_game');
  return value;
}
export const digest = value => createHash('sha256').update(value).digest('hex');
export function email(value) {
  need(typeof value === 'string' && value.length <= 254, 'invalid_email');
  const result = value.trim().toLowerCase();
  need(/^[a-z0-9.!#$%&'*+\/?^_`{|}~-]{1,64}@[a-z0-9](?:[a-z0-9.-]{0,188}[a-z0-9])?\.[a-z]{2,63}$/.test(result)
    && !result.includes('..'), 'invalid_email');
  return result;
}
export const uuid = value => typeof value === 'string' && /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(value);

// Reviewed loader names only. Download addresses and local paths are absent.
const universal = ['version.dll','dinput8.dll','winmm.dll','dxgi.dll','d3d9.dll','d3d10.dll','d3d11.dll','d3d12.dll','dsound.dll','wininet.dll','winhttp.dll','binkw64.dll','bink2w64.dll','xinput1_1.dll','xinput1_2.dll','xinput1_3.dll','xinput1_4.dll','xinput9_1_0.dll','xinputuap.dll'];
export const schemes = {
  'optiscaler-nr-presr-mfg': ['dxgi.dll','winmm.dll','version.dll','dbghelp.dll','d3d12.dll','wininet.dll','winhttp.dll','OptiScaler.asi'],
  'anr-fg': ['dxgi.dll','winmm.dll','version.dll'],
  'mfg-unlock-renodx-x86': ['d3d9.dll','d3d11.dll'],
  'mfg-unlock-renodx': ['dxgi.dll','version.dll','winmm.dll','dinput8.dll','d3d12.dll','d3d11.dll'],
  'dlssg-transfusion-1.4.5.3': [...universal, 'rtx-encore.asi'],
  'rtx40mfg-1.3.3-hf2': [...universal, 'OptiScaler/plugins/MFGUnlocker.asi'],
  'mfg-unlocker-1.6.1-compat': [...universal, 'OptiScaler/plugins/MFGUnlocker.asi'],
  'upstream-0.3.5-310-9': ['version.dll','winmm.dll','dbghelp.dll','dinput8.dll','dxgi.dll','d3d12.dll'],
  'dlssg-0.4.2-stock-compat': ['version.dll','winmm.dll','dbghelp.dll','dinput8.dll','dxgi.dll','d3d12.dll'],
  'rtxfg-0.3.5-dx12-vulkan': ['version.dll','winmm.dll','dbghelp.dll','dinput8.dll','dxgi.dll','d3d12.dll'],
  'rtxfg-0.4.1-dx12-vulkan': ['version.dll','winmm.dll','dbghelp.dll','dinput8.dll','dxgi.dll','d3d12.dll'],
  'pipotoufik-mfg-vulkan-sm86-7': ['version.dll'],
  'pipo-sm86-10': ['version.dll','winmm.dll','dbghelp.dll','dinput8.dll','dxgi.dll','d3d12.dll'],
};
export const NOTES_LIMIT = 5000;
export function creatorLinks(input) {
  if (input === undefined) return {};
  exact(input, ['douyin','bilibili','heybox','tutorial']);
  const out = {};
  for (const [kind, raw] of Object.entries(input)) {
    need(typeof raw === 'string', 'invalid_creator_link');
    const value = raw.trim();
    if (!value) continue;
    need(Buffer.byteLength(value) <= 2048 && /^https:\/\//i.test(value) && !/[\s\\\p{Cc}]/u.test(value), 'invalid_creator_link');
    let url;
    try { url = new URL(value); } catch { throw new ApiError('invalid_creator_link'); }
    const host = url.hostname;
    need(url.protocol === 'https:' && !url.username && !url.password && host.includes('.')
      && !host.split('.').some(part => !part) && !/^[\d.]+$|:|\.(?:local|localhost|internal|lan|home|arpa)$/i.test(host),
      'invalid_creator_link');
    if (kind !== 'tutorial') {
      const path = url.pathname.replace(/\/+$/, '');
      const id = url.searchParams.getAll('user_id');
      need(!url.port && (
        kind === 'douyin' && ['www.douyin.com','douyin.com'].includes(host) && /^\/user\/[\w-]{1,160}$/.test(path)
        || kind === 'bilibili' && host === 'space.bilibili.com' && /^\/[0-9]+$/.test(path)
        || kind === 'heybox' && ['www.xiaoheihe.cn','xiaoheihe.cn'].includes(host)
          && path === '/bbs/user_profile_share' && id.length === 1 && /^[\w-]{1,160}$/.test(id[0])
      ), 'invalid_creator_link');
      url.search = '';
      url.hash = '';
      if (kind === 'heybox') url.searchParams.set('user_id',id[0]);
    }
    out[kind] = url.href;
  }
  return out;
}
export function legacyNotes(notes) {
  const chars=[...notes], suffix='\n[完整备注请使用新版管理器查看]';
  return chars.length<=500 ? notes : chars.slice(0,500-[...suffix].length).join('')+suffix;
}
export function recipe(input) {
  exact(input, ['schema','game','title','subtitle','notes','scheme','patchVersion','entries','renderer','gpuModel','cpuModel','driver','gpuAlias','neuralRuntime','platform','edition','presets','runtimes','links','authorName','mfgAsi']);
  const subtitle = input.subtitle === undefined ? '' : text(input.subtitle,80,true);
  const cpuModel = input.cpuModel === undefined ? '' : text(input.cpuModel,80,true);
  need(!/[\p{Cc}\p{Zl}\p{Zp}]/u.test(subtitle + cpuModel),'invalid_text');
  const authorName = input.authorName === undefined ? '' : text(input.authorName, 32, true);
  need(!/[\p{Cc}\p{Zl}\p{Zp}]/u.test(authorName), 'invalid_text');
  const links = creatorLinks(input.links);
  need(input.schema === 1, 'unsupported_schema');
  exact(input.game, ['id','name']);
  const game = { id: gameId(input.game.id), name: text(input.game.name, 120) };
  if (game.id.startsWith('custom:')) {
    need(game.id === 'custom:' + digest(game.name.replace(/\s+/gu,' ').toLowerCase()), 'game_name_mismatch');
  }
  need(Object.hasOwn(schemes, input.scheme), 'unsupported_scheme');
  need(Array.isArray(input.entries) && input.entries.length > 0 && input.entries.length <= 6
    && new Set(input.entries).size === input.entries.length
    && input.entries.every(e => schemes[input.scheme].includes(e)), 'invalid_entries');
  need(!input.entries.some(e => e.endsWith('.asi')) || input.entries.length === 1, 'plugin_proxy_conflict');
  need(!['anr-fg','mfg-unlock-renodx','mfg-unlock-renodx-x86','optiscaler-nr-presr-mfg'].includes(input.scheme) || input.entries.length === 1, 'invalid_entries');
  if (input.scheme==='rtx40mfg-1.3.3-hf2' && /^1\.8\./.test(input.patchVersion)) {
    need(input.entries.length===1,'invalid_entries');
  }
  if (input.scheme === 'pipo-sm86-10' && input.patchVersion === '0.4.5-pipo') {
    need(input.entries.length === 1, 'invalid_entries');
  }
  need(typeof input.patchVersion === 'string' && /^\d+\.\d+\.\d+(?:[-+][a-zA-Z0-9.-]+)?$/.test(input.patchVersion)
    && input.patchVersion.length <= 40, 'invalid_patch_version');
  need(['dx12','vulkan','dx11','unknown'].includes(input.renderer), 'invalid_renderer');
  if (input.scheme==='dlssg-0.4.2-stock-compat') need(input.patchVersion==='0.4.2','invalid_patch_version');
  need(['unchanged','rtx4060','rtx5090','unknown'].includes(input.gpuAlias) || gpuModels.has(input.gpuAlias), 'invalid_gpu_alias');
  need(['none','310.9.16','unknown'].includes(input.neuralRuntime), 'invalid_neural_runtime');
  need(input.platform===undefined || ['unknown','steam','epic','ea','gog','ubisoft','xbox','battlenet','wegame','hoyo','cube','sonkwo','standalone'].includes(input.platform),'invalid_platform');
  const runtimes=input.runtimes===undefined?undefined:runtimeSnapshot(input.runtimes);
  if (hasYanyunKit(runtimes)) {
    const supported = (input.scheme==='upstream-0.3.5-310-9' && ['0.4.2','0.4.3','0.4.3+bugfix.2'].includes(input.patchVersion))
      || (input.scheme==='rtxfg-0.4.1-dx12-vulkan' && ['0.4.2+rtxfg.3','0.4.3+rtxfg.1'].includes(input.patchVersion));
    need(supported && input.entries.length===1 && input.entries[0]==='version.dll' && input.neuralRuntime==='none',
      'unsupported_runtime_for_scheme');
  }
  if(runtimes?.components.some(c=>c.kind==='encorefg')) need(input.scheme==='dlssg-transfusion-1.4.5.3' && Number(input.patchVersion.split('.')[0])>=2,'unsupported_runtime_for_scheme');
  if(runtimes?.components.some(c=>c.kind==='optiscaler-sl')) need(input.scheme==='optiscaler-nr-presr-mfg','unsupported_runtime_for_scheme');
  if (runtimes?.components.some(c=>c.kind==='renodx-sl')) need(input.scheme==='mfg-unlock-renodx','unsupported_runtime_for_scheme');
  if (input.scheme==='mfg-unlock-renodx-x86') {
    need(input.patchVersion==='2.1.1','invalid_patch_version');
    need(input.neuralRuntime==='none' && !runtimes?.components.length,'unsupported_runtime_for_scheme');
  }
  if (input.scheme==='mfg-unlock-renodx') {
    need(['2.0.0','2.1.1'].includes(input.patchVersion),'invalid_patch_version');
    const parts=runtimes?.components ?? [];
    need(parts.every(c=>c.source!=='patch' && (c.source!=='game' || ['sr','rr','fg','nr'].includes(c.kind))),'unsupported_runtime_for_scheme');
    const intel=parts.filter(c=>['xess_fg','xell'].includes(c.kind));
    need(!intel.length || (intel.length===2 && intel.every(c=>c.source==='managed' && c.packageVersion==='3.0.2'
      && c.versions.length===1 && c.versions[0]===(c.kind==='xess_fg'?'1.3.1.78':'1.3.2.10'))),'invalid_runtime_package');
  }
  const accel=runtimes?.components.find(c=>c.kind==='optiscaler-srrr');
  if(accel) need(input.scheme==='optiscaler-nr-presr-mfg' &&
    input.patchVersion===accel.packageVersion,'unsupported_runtime_for_scheme');
  if(input.scheme==='mfg-unlocker-1.6.1-compat'){
    need(input.patchVersion==='1.6.1','invalid_patch_version');
    need(input.neuralRuntime==='none' && (!runtimes || runtimes.components.every(c=>c.kind!=='nr' && (c.source!=='managed' || c.kind==='streamline'))),'unsupported_runtime_for_scheme');
  }
  const presets=input.presets===undefined ? undefined : presetSnapshot(input.presets,input.scheme,input.patchVersion);
  const asi=input.mfgAsi;
  if(asi!==undefined) {
    exact(asi,['host','supplement']);
    need(input.scheme==='rtx40mfg-1.3.3-hf2' && input.entries.length===1 &&
      input.entries[0]==='OptiScaler/plugins/MFGUnlocker.asi' &&
      ['1.7.3','1.8.0','1.8.1','1.8.2'].includes(input.patchVersion) &&
      schemes['optiscaler-nr-presr-mfg'].includes(asi.host) &&
      !Object.keys(presets?.values || {}).some(key=>key.startsWith('rtx_xemfg') || key==='rtx_feed_quality') &&
      typeof asi.supplement==='boolean' && (!asi.supplement || ['1.8.0','1.8.1'].includes(input.patchVersion)),
      'invalid_mfg_asi');
  } else {
    need(!Object.keys(presets?.values || {}).some(key=>key.startsWith('rtx_asi_')),'invalid_mfg_asi');
  }
  return { schema: 1, game, title: text(input.title, 80), notes: text(input.notes || '', NOTES_LIMIT, true),
    ...(asi ? {mfgAsi:{host:asi.host,supplement:asi.supplement}} : {}),
    ...(Object.keys(links).length ? {links} : {}),
    ...(authorName ? {authorName} : {}),
    ...(subtitle ? {subtitle} : {}), ...(cpuModel ? {cpuModel} : {}),
    ...(presets ? {presets} : {}),
    ...(runtimes===undefined?{}:{runtimes}),
    ...(input.platform?{platform:input.platform}:{}),...(input.edition?{edition:text(input.edition,80)}:{}),
    scheme: input.scheme, patchVersion: input.patchVersion, entries: input.entries,
    renderer: input.renderer, gpuModel: text(input.gpuModel || '', 80, true),
    driver: text(input.driver || '', 40, true), gpuAlias: input.gpuAlias, neuralRuntime: input.neuralRuntime };
}
