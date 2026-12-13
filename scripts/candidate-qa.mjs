// QA never publishes, modifies a release or changes the desktop update feed.
import { execFileSync } from 'node:child_process';
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { loadPublicKey } from './update-signatures.mjs';
import { verifyReleaseAssets } from './verify-release-assets.mjs';

const repo = 'bildhaus/explorie';
const suffix = { windows: 'windows-x64-setup-unsigned.exe', macos: 'macos-arm64.dmg' };
const gh = (...args) => execFileSync('gh', args, { encoding: 'utf8', maxBuffer: 2 ** 21 });
const api = (route) => JSON.parse(gh('api', `repos/${repo}/${route}`));
const name = (version, platform) => `explorie-${version}-${suffix[platform]}`;

export function previousVersion(release, version) {
  const tag = release.tag_name;
  if (release.draft !== false || release.prerelease !== false || !/^v\d+\.\d+\.\d+$/.test(tag)
    || tag.slice(1).localeCompare(version, 'en', { numeric: true }) >= 0) {
    throw new Error(`Expected a published version below v${version}, got ${tag}`);
  }
  return tag.slice(1);
}

export function publicAsset(release, version, platform) {
  const filename = name(version, platform);
  const assets = release.assets.filter(a => a.name === filename);
  const asset = assets[0];
  if (release.tag_name !== `v${version}` || release.draft !== false || release.prerelease !== false
    || assets.length !== 1 || asset.state !== 'uploaded' || !Number.isSafeInteger(asset.size) || asset.size <= 0
    || !/^sha256:[a-f0-9]{64}$/.test(asset.digest)
    || asset.browser_download_url !== `https://github.com/${repo}/releases/download/v${version}/${filename}`) {
    throw new Error(`Invalid public release or asset for ${filename}`);
  }
  return asset;
}

export function checkPublished(release, version, hashes) {
  if (release.assets.length !== 2) throw new Error('Expected exactly two public assets');
  for (const platform of Object.keys(suffix)) {
    const asset = publicAsset(release, version, platform);
    if (asset.digest !== `sha256:${hashes[platform]?.toLowerCase()}`) throw new Error(`Unexpected public digest for ${platform}`);
  }
}

// Read-only Actions tokens cannot see drafts. Smoke-test the exact installer
// from the successful tag workflow, which verified these bytes against GitHub.
async function fromBuild(directory, version, platform) {
  const tag = `v${version}`;
  const [run] = JSON.parse(gh('run', 'list', '-R', repo, '--workflow', 'build-release.yml',
    '--branch', tag, '--event', 'push', '--status', 'success', '--limit', '1',
    '--json', 'databaseId,headBranch,headSha'));
  if (!run || run.headBranch !== tag || run.headSha !== gh('api', `repos/${repo}/commits/${tag}`, '--jq', '.sha').trim()) {
    throw new Error(`Missing successful release build at ${tag}`);
  }
  gh('run', 'download', String(run.databaseId), '-R', repo, '-n', `explorie-installer-${platform}`, '-D', directory);
  const line = await readFile(path.join(directory, `SHA256SUMS-${platform}.txt`), 'utf8');
  const match = /^([a-f0-9]{64}) [ *](.+)$/.exec(line.trim());
  if (match?.[2] !== name(version, platform)) throw new Error('Unexpected installer checksum entry');
  return { sha256: match[1], run: run.databaseId };
}

async function fromDraft(directory, version, platform, previous, env) {
  const tag = `v${version}`;
  const id = gh('release', 'view', tag, '-R', repo, '--json', 'databaseId', '--jq', '.databaseId').trim();
  const draft = api(`releases/${id}`);
  gh('release', 'download', tag, '-R', repo, '-D', directory,
    ...Object.keys(suffix).flatMap(p => ['--pattern', name(version, p)]));
  await verifyReleaseAssets(draft, directory, repo, tag, undefined, await loadPublicKey());
  const metadata = path.join(directory, 'draft.json');
  await writeFile(metadata, JSON.stringify(draft));
  const tests = ['updater::tests::candidate_release_discovery'];
  if (platform === 'windows') tests.push('integration::tests::windows_system_open_produces_a_real_shell_side_effect');
  for (const test of tests) {
    const output = execFileSync('cargo', ['test', '--locked', '-p', 'explorie-native-services',
      '--no-default-features', '--lib', test, '--', '--ignored', '--exact'], {
      encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'],
      env: { ...env, EXPLORIE_QA_RELEASE_JSON: metadata, EXPLORIE_QA_PREVIOUS_VERSION: previous,
        EXPLORIE_QA_CANDIDATE_VERSION: version },
    });
    if (!output.includes('test result: ok. 1 passed')) throw new Error(`Test did not run: ${test}`);
  }
  console.log('Verified both draft downloads and simulated public discovery for both platforms.');
  const hashes = Object.fromEntries(Object.keys(suffix).map(p =>
    [p, draft.assets.find(asset => asset.name === name(version, p)).digest.slice(7)]));
  return { sha256: hashes[platform], draftId: draft.id, hashes };
}

async function main() {
  const { version } = JSON.parse(await readFile('package.json', 'utf8'));
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error('Expected a stable candidate version');
  const mode = process.argv[2] ?? '--draft';
  if (mode === '--published') {
    const hashes = { windows: process.env.WINDOWS_ATTESTED_SHA256, macos: process.env.MACOS_ATTESTED_SHA256 };
    if (!hashes.windows && !hashes.macos) {
      const proof = JSON.parse(await readFile('.release-checks/platform-proof.json', 'utf8'));
      if (proof.candidateTag !== `v${version}`) throw new Error('Wrong proof version');
      for (const p of Object.keys(suffix)) hashes[p] = proof[p].sha256;
    }
    const response = await fetch(`https://api.github.com/repos/${repo}/releases/latest`, { signal: AbortSignal.timeout(15000) });
    if (!response.ok) throw new Error(`Public latest release returned HTTP ${response.status}`);
    checkPublished(await response.json(), version, hashes);
    console.log(`Public latest release serves both tested v${version} assets.`);
    return;
  }
  if (!['--build', '--draft'].includes(mode)) throw new Error('Use --draft, --build or --published');
  const platform = { darwin: 'macos', win32: 'windows' }[process.platform];
  if (!platform) throw new Error('Run upgrade QA on Windows or macOS');
  if (mode === '--build' && process.env.RELEASE_TAG && process.env.RELEASE_TAG !== `v${version}`) {
    throw new Error('Release workflow tag does not match the checkout');
  }
  const latest = api('releases/latest');
  const previous = previousVersion(latest, version);
  const old = publicAsset(latest, previous, platform);
  const directory = await mkdtemp(path.join(os.tmpdir(), 'explorie-packages-'));
  const env = { ...process.env };
  delete env.GH_TOKEN;
  delete env.GITHUB_TOKEN;
  try {
    const candidate = mode === '--build' ? await fromBuild(directory, version, platform)
      : await fromDraft(directory, version, platform, previous, env);
    gh('release', 'download', latest.tag_name, '-R', repo, '--pattern', old.name, '-D', directory);
    const args = [path.join(directory, old.name), path.join(directory, name(version, platform)),
      previous, version, old.digest.slice(7), candidate.sha256];
    const [binary, ...script] = platform === 'macos' ? ['bash', 'scripts/qa-upgrade-macos.sh']
      : ['pwsh', '-NoProfile', '-File', 'scripts/qa-upgrade-windows.ps1'];
    execFileSync(binary, [...script, ...args], { stdio: 'inherit', env });
    const report = { platform, version, previous, previousSha256: old.digest.slice(7), ...candidate,
      testedAt: new Date().toISOString(), ci: process.env.GITHUB_ACTIONS === 'true' };
    const output = `.release-checks/v${version}/upgrade-${platform}-${mode.slice(2)}.json`;
    await mkdir(path.dirname(output), { recursive: true });
    await writeFile(output, JSON.stringify(report, null, 2) + '\n');
    console.log(`Upgrade passed. Evidence saved to ${output}`, report);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main();
}
