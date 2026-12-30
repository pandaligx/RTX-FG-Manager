import {exact,need} from './contracts.mjs';
const version=v=>typeof v==='string' && (v==='unknown' || v.length<=40 && /^\d{1,10}\.\d{1,10}\.\d{1,10}(?:\.\d{1,10})?$/.test(v));
export const kitVisibilitySql = supportsKit => supportsKit ? '' : " AND NOT EXISTS (SELECT 1 FROM json_each(r.content,'$.runtimes.components') c WHERE json_extract(c.value,'$.kind')='yanyun-nr')";
export const hasYanyunKit = snapshot => snapshot?.components.some(c => c.kind === 'yanyun-nr') ?? false;
export function runtimeSnapshot(input){
  exact(input,['schema','components']);
  need(input.schema===1 && Array.isArray(input.components) && input.components.length<=21,'invalid_runtime_snapshot');
  const seen=new Set();
  const components=input.components.map(c=>{
    exact(c,['kind','versions','source','packageVersion']);
    need(['sr','rr','fg','nr','xess','xess_fg','xell','encorefg','streamline','optiscaler-sl','renodx-sl','optiscaler-srrr','yanyun-nr'].includes(c.kind)
      && ['game','patch','managed'].includes(c.source),'invalid_runtime_component');
    const key=c.source+':'+c.kind;need(!seen.has(key),'duplicate_runtime_component');seen.add(key);
    need(Array.isArray(c.versions) && c.versions.length>0 && c.versions.length<=8
      && c.versions.every(version) && new Set(c.versions).size===c.versions.length,'invalid_runtime_version');
    need(c.source!=='managed' || ['xess_fg','xell','encorefg','streamline','optiscaler-sl','renodx-sl','optiscaler-srrr','yanyun-nr'].includes(c.kind),'invalid_runtime_source');
    if(c.kind==='optiscaler-srrr') need(c.source==='managed' && ['0.10.11','0.10.16','0.10.17','0.10.19'].includes(c.packageVersion) &&
      c.versions.length===1 && c.versions[0]===c.packageVersion,'invalid_optiscaler_extension');
    need(c.packageVersion===undefined || c.source==='managed' && version(c.packageVersion) && c.packageVersion!=='unknown','invalid_runtime_package');
    if (c.kind==='yanyun-nr') {
      need(c.source==='managed' && c.packageVersion==='1.0.0' && c.versions.length===1 && c.versions[0]==='310.9.16',
        'invalid_yanyun_kit');
      need(!input.components.some(other=>other?.kind==='nr'),'duplicate_runtime_component');
    }
    need(!['streamline','optiscaler-sl','renodx-sl'].includes(c.kind) || c.source==='managed' && c.packageVersion==='2.14.16' && c.versions.length===1 && c.versions[0]===c.packageVersion,'invalid_native_streamline_set');
    need(c.kind!=='encorefg' || c.source==='managed' && c.packageVersion==='2.14.16' && c.versions.length===2 && c.versions.map(v=>v.endsWith('.0') && v.split('.').length===4?v.slice(0,-2):v).sort().join(',')==='2.14.16,310.9.16','invalid_added_fg_set');
    return {kind:c.kind,source:c.source,versions:[...c.versions].sort(),...(c.packageVersion===undefined?{}:{packageVersion:c.packageVersion})};
  }).sort((a,b)=>(a.source+':'+a.kind).localeCompare(b.source+':'+b.kind,'en'));
  return {schema:1,components};
}
