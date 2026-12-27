// Invoked by the Rust integration test with serialized, local-only preset data.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { presetSnapshot } from '../src/presets.mjs';

const rows = readFileSync(process.argv[2], 'utf8').trim().split('\n');
let accepted = 0, releases = 0;
const rejected = { unsupported_preset_version: 0, invalid_preset_value: 0 };
for (const line of rows) {
  const { scheme, version, tag, body, error } = JSON.parse(line);
  const label = `${scheme} ${version} ${tag}`;
  if (tag === 'defaults') {
    releases++;
    assert.equal(error, null, label);
  }
  if (error === null) {
    assert.deepEqual(presetSnapshot(body, scheme, version), body, label);
    accepted++;
  } else {
    // A field may be valid in a newer release but absent in this one, or
    // the release may expose the field with a smaller set of values.
    assert.throws(() => presetSnapshot(body, scheme, version), err => {
      if (err.status !== 400 || !Object.hasOwn(rejected, err.message)) return false;
      rejected[err.message]++;
      return true;
    }, label);
  }
}
assert.ok(releases > 0 && accepted >= releases);
console.log({ releases, cases: rows.length, accepted, rejected });
