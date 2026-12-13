import assert from 'node:assert/strict';
import test from 'node:test';
import { checkPublished, previousVersion, publicAsset } from './candidate-qa.mjs';

const hashes = { windows: 'a'.repeat(64), macos: 'b'.repeat(64) };
const version = '0.0.10';

function release() {
  const assets = ['windows-x64-setup-unsigned.exe', 'macos-arm64.dmg'].map(suffix => {
    const name = `explorie-${version}-${suffix}`;
    return {
      name, size: 12345678, state: 'uploaded',
      digest: 'sha256:' + (suffix.startsWith('windows') ? hashes.windows : hashes.macos),
      browser_download_url: `https://github.com/bildhaus/explorie/releases/download/v${version}/${name}`,
    };
  });
  return { draft: false, prerelease: false, tag_name: `v${version}`, assets };
}

test('only an older public stable release can supply the baseline', () => {
  const old = release();
  assert.equal(previousVersion(old, '0.0.11'), version);
  for (const next of [version, '0.0.9']) assert.throws(() => previousVersion(old, next));
  for (const patch of [{ draft: true }, { prerelease: true }, { tag_name: 'latest' }]) {
    assert.throws(() => previousVersion({ ...old, ...patch }, '0.0.11'));
  }
});

test('public latest must expose exactly the two attested installers at their tagged URLs', () => {
  checkPublished(release(), version, hashes);
  checkPublished(release(), version, { ...hashes, macos: hashes.macos.toUpperCase() });
  for (const patch of [{ draft: true }, { prerelease: true }, { tag_name: 'v0.0.9' }]) {
    assert.throws(() => checkPublished({ ...release(), ...patch }, version, hashes));
  }
  for (const patch of [{ state: 'open' }, { size: 0 }, { digest: null },
    { browser_download_url: 'https://github.com/bildhaus/explorie/releases/download/untagged-123/file' },
    { browser_download_url: 'https://example.com/file' }]) {
    const data = release();
    Object.assign(data.assets[0], patch);
    assert.throws(() => publicAsset(data, version, 'windows'));
  }
  for (const platform of Object.keys(hashes)) {
    assert.throws(() => checkPublished(release(), version, { ...hashes, [platform]: 'f'.repeat(64) }));
  }
  const data = release();
  data.assets.push(data.assets[0]);
  assert.throws(() => checkPublished(data, version, hashes));
  assert.throws(() => publicAsset(data, version, 'windows'));
});
