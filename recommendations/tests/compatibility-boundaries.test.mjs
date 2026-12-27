import test from 'node:test';
import assert from 'node:assert/strict';
import { openStore } from '../src/store.mjs';
import { createApi } from '../src/api.mjs';
import { legacyNotes, recipe } from '../src/contracts.mjs';
import { presetSnapshot } from '../src/presets.mjs';

const bounds = (lo, hi) => ({ rtx_dlss_low: String(lo), rtx_dlss_high: String(hi) });
function preset(values, defaults = values) {
  return presetSnapshot({ schema: 1, profile: 'rtxmfg_universal_133', values, defaults },
    'rtx40mfg-1.3.3-hf2', '1.8.2');
}

test('inverted MFG DLSS limits in the defaults are rejected even when values are valid', () => {
  assert.throws(() => preset(bounds(40, 77), bounds(91, 80)), /invalid_preset_combination/);
});

test('all allowed DLSS lower and upper bounds include equality', () => {
  for (let high = 50; high <= 100; high++) {
    for (let low = 30; low <= 100; low++) {
      const limits = bounds(low, high);
      if (low <= high) assert.deepEqual(preset(limits).values, limits);
      else assert.throws(() => preset(limits), /invalid_preset_combination/);
    }
  }
});

test('the multiplier cap includes the original frame', () => {
  for (let n = 1; n <= 5; n++) {
    for (const m of [0, 2, 3, 4, 5, 6]) {
      const values = { max_interpolated_frames: String(n), force_multiplier: String(m) };
      const send = () => presetSnapshot({ schema: 1, profile: 'mfg_vulkan_sm86_7', values, defaults: values },
        'pipotoufik-mfg-vulkan-sm86-7', '0.3.0');
      if (m <= n + 1) assert.deepEqual(send().values, values);
      else assert.throws(send, /invalid_preset_combination/);
    }
  }
});

test('legacy notes count emoji once and keep the 500th character', () => {
  for (let n = 497; n <= 503; n++) {
    const notes = '中🎃'.repeat(248) + '字'.repeat(n - 496);
    assert.equal([...notes].length, n);
    if (n <= 500) assert.equal(legacyNotes(notes), notes);
    else assert.equal([...legacyNotes(notes)].length, 500);
  }
});

// Use an in-memory store and the same request handler as clients. No HTTP or mail.
function fixture(t) {
  const db = openStore(':memory:');
  t.after(() => db.close());
  let delivered;
  const api = createApi(db, {
    secret: 'test-only-'.repeat(6), now: () => 1800000000,
    sendCode: async (_email, code) => { delivered = code; },
  });
  const call = (method, path, body, token) => api({
    method, url: new URL(path, 'http://localhost'), body, ip: 'unit-only',
    headers: token ? { authorization: 'Bearer ' + token } : {},
  });
  const user = async () => {
    const { challenge } = await call('POST', '/v1/auth/code', { email: 'fixture@example.invalid' });
    return call('POST', '/v1/auth/verify', { challenge, code: delivered });
  };
  return { db, user, call };
}

const content = recipe({
  schema: 1, game: { id: 'steam:292030', name: 'Game' }, title: 'Test', notes: '',
  scheme: 'dlssg-transfusion-1.4.5.3', patchVersion: '1.1.4', entries: ['dxgi.dll'],
  renderer: 'dx12', gpuModel: '', driver: '', gpuAlias: 'unchanged', neuralRuntime: 'none',
});

function add(db, owner, count) {
  const insert = db.prepare('INSERT INTO recipes(id,author,game,content,updated,submission,created) VALUES(?,?,?,?,?,?,?)');
  const ids = [];
  for (let i = 0; i < count; i++) {
    const id = '00000000-0000-4000-8000-' + String(i).padStart(12, '0');
    ids.push(id);
    insert.run(id, owner, content.game.id, JSON.stringify(content), 1700000000 - i, id, 1700000000 - i);
  }
  return ids;
}

test('my recipes sort by downloads and break ties with update time', async t => {
  const f = fixture(t);
  const u = await f.user();
  const ids = add(f.db, u.user.id, 4);
  for (const [i, n] of [1, 3, 3, 0].entries()) {
    for (let k = 0; k < n; k++) f.db.prepare('INSERT INTO recipe_installs VALUES(?,?)').run(ids[i], String(k));
  }
  const page = await f.call('GET', '/v1/recipes?game=steam:292030&mine=1&sort=downloads', null, u.token);
  assert.deepEqual(page.items.map(x => x.id), [ids[1], ids[2], ids[0], ids[3]]);
});

test('all sorts return each card once at page boundaries', async t => {
  for (const n of [0, 1, 23, 24, 25, 47, 48, 49, 71, 72, 73]) {
    const f = fixture(t);
    f.db.prepare('INSERT INTO users VALUES(?,?,0,0)').run('author', 'offline@example.invalid');
    const expected = add(f.db, 'author', n);
    for (const sort of ['likes', 'downloads', 'updated']) {
      const got = [];
      let offset = 0;
      while (offset !== null) {
        const p = await f.call('GET', '/v1/recipes?game=steam:292030&sort=' + sort + '&offset=' + offset);
        assert.equal(p.total, n);
        assert.equal(p.items.length, Math.min(24, n - offset));
        got.push(...p.items.map(i => i.id));
        assert.equal(p.nextOffset, got.length === n ? null : offset + 24);
        offset = p.nextOffset;
      }
      assert.deepEqual(got, expected);
    }
  }
});
