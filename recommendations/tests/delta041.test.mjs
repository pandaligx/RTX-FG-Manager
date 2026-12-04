import {test} from 'node:test';
import assert from 'node:assert/strict';
import {recipe} from '../src/contracts.mjs';
import {presetMetadata, presetSnapshot} from '../src/presets.mjs';

test('custom Delta 041 is separate from legacy and accepts only public parameters',()=>{
  const c={schema:1,game:{id:'steam:2507950',name:'Delta Force'},title:'4X',notes:'',
    scheme:'rtxfg-0.4.1-dx12-vulkan',patchVersion:'0.4.1',entries:['version.dll'],renderer:'dx12',
    gpuModel:'RTX 3060',driver:'',gpuAlias:'unchanged',neuralRuntime:'none',
    presets:{schema:1,profile:'upstream041',values:{fg_engine:'XeSS',max_generated_frames:'3',optimized:'1'},
      defaults:{fg_engine:'DLSS',max_generated_frames:'3',optimized:'1'}}};
  assert.deepEqual(recipe(c).presets,c.presets);
  for (const patchVersion of ['0.4.1+rtxfg.2','0.4.2+rtxfg.1','0.4.2+rtxfg.2']) {
    const dlss=structuredClone(c);
    dlss.patchVersion=patchVersion;
    dlss.presets.values.fg_engine='DLSS';
    dlss.presets.values.max_generated_frames='5';
    assert.deepEqual(recipe(dlss).presets,dlss.presets);
  }
  assert.throws(()=>recipe({...c,scheme:'rtxfg-0.3.5-dx12-vulkan'}));
  const bad=structuredClone(c);
  bad.presets.values.DeltaForceRuntimeId='a'.repeat(32);
  bad.presets.defaults.DeltaForceRuntimeId='a'.repeat(32);
  assert.throws(()=>recipe(bad));
  const excessive=structuredClone(c);excessive.presets.values.max_generated_frames='5';
  assert.throws(()=>recipe(excessive));
  assert.equal(presetMetadata()['rtxfg-0.3.5-dx12-vulkan'].profile,'upstream035');
  assert.equal(presetMetadata()['upstream-0.3.5-310-9'].from_041.profile,'upstream041');
});

test('0.4.3 ray reconstruction is shared only with compatible scheme revisions',()=>{
  const snap={schema:1,profile:'upstream043',values:{rr_mode:'Mixed'},defaults:{rr_mode:'Off'}};
  for(const scheme of ['upstream-0.3.5-310-9','rtxfg-0.4.1-dx12-vulkan']){
    assert.deepEqual(presetSnapshot(snap,scheme,'0.4.3'),snap);
    assert.throws(()=>presetSnapshot(snap,scheme,'0.4.2+rtxfg.3'));
    const excessive={...snap,values:{fg_engine:'XeSS',max_generated_frames:'5'},
      defaults:{fg_engine:'DLSS',max_generated_frames:'3'}};
    assert.throws(()=>presetSnapshot(excessive,scheme,'0.4.3'));
  }
  assert.throws(()=>presetSnapshot(snap,'rtxfg-0.3.5-dx12-vulkan','0.4.3'));
});
