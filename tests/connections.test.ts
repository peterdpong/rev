import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  mkdir,
  mkdtemp,
  readFile,
  realpath,
  rm,
  writeFile,
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

import {
  CONNECTIONS,
  ConnectionSignInManager,
  checkConnection,
  checkConnections,
  clearLatestVersionCache,
  compareVersions,
  detectConnectionSource,
  fetchLatestGhVersion,
  ghReleaseAsset,
  installGhRelease,
  parseChecksums,
  parseDeviceCodePrompt,
  parseGhAuth,
  parseGhVersion,
  updateConnection,
  type ConnectionDefinition,
} from '../core/connections';
import { HostService } from '../core/host';

const execFileAsync = promisify(execFile);

test('gh version and both auth status formats are parsed', () => {
  assert.equal(
    parseGhVersion(
      'gh version 2.62.0 (2024-11-14)\nhttps://github.com/cli/cli/releases/tag/v2.62.0\n',
    ),
    '2.62.0',
  );
  assert.deepEqual(
    parseGhAuth({
      code: 0,
      stdout:
        'github.com\n  ✓ Logged in to github.com account octocat (keyring)\n',
      stderr: '',
    }),
    { signedIn: true, account: 'octocat' },
  );
  assert.deepEqual(
    parseGhAuth({
      code: 0,
      stdout: '',
      stderr:
        'github.com\n  ✓ Logged in to github.com as hubot (oauth_token)\n',
    }),
    { signedIn: true, account: 'hubot' },
  );
  assert.equal(
    parseGhAuth({
      code: 1,
      stdout: '',
      stderr: 'You are not logged into any GitHub hosts.',
    }).signedIn,
    false,
  );
});

test('version comparison, release assets, checksums and device code prompt parsing work', () => {
  assert.equal(compareVersions('2.62.0', '2.106.1'), -1);
  assert.equal(compareVersions('2.106.1', '2.106.1'), 0);
  assert.equal(compareVersions('v2.106.1', '2.62.0'), 1);
  assert.equal(compareVersions('2.106.1-rc.1', '2.106.1'), -1);

  assert.deepEqual(ghReleaseAsset('v2.106.1', 'darwin', 'arm64'), {
    file: 'gh_2.106.1_macOS_arm64.zip',
    dir: 'gh_2.106.1_macOS_arm64',
    archive: 'zip',
  });
  assert.deepEqual(ghReleaseAsset('2.106.1', 'linux', 'x64'), {
    file: 'gh_2.106.1_linux_amd64.tar.gz',
    dir: 'gh_2.106.1_linux_amd64',
    archive: 'tar.gz',
  });
  assert.equal(ghReleaseAsset('2.106.1', 'win32', 'x64'), undefined);

  const hash = 'a'.repeat(64);
  const checksums = parseChecksums(
    `${hash}  gh_2.106.1_macOS_arm64.zip\ninvalid line\n`,
  );
  assert.equal(checksums.get('gh_2.106.1_macOS_arm64.zip'), hash);

  assert.deepEqual(
    parseDeviceCodePrompt(
      '! First copy your one-time code: 8EFD-434F\nOpen this URL to continue in your web browser: https://github.com/login/device\n',
      'https://github.com/login/device',
    ),
    { code: '8EFD-434F', url: 'https://github.com/login/device' },
  );
});

async function isolateEnv(
  t: test.TestContext,
  binDir: string,
  dataDir: string,
) {
  const prevPath = process.env.PATH;
  const prevData = process.env.SIFT_DATA_DIR;
  process.env.PATH = binDir;
  process.env.SIFT_DATA_DIR = dataDir;
  clearLatestVersionCache();
  t.after(() => {
    clearLatestVersionCache();
    if (prevPath === undefined) delete process.env.PATH;
    else process.env.PATH = prevPath;
    if (prevData === undefined) delete process.env.SIFT_DATA_DIR;
    else process.env.SIFT_DATA_DIR = prevData;
  });
}

async function fakeGh(
  t: test.TestContext,
  options: { signedIn: boolean; version?: string; managed?: boolean },
) {
  const root = await realpath(await mkdtemp(path.join(tmpdir(), 'sift-conn-')));
  t.after(() => rm(root, { recursive: true, force: true }));
  const dataDir = path.join(root, 'data');
  const bin = options.managed
    ? path.join(dataDir, 'bin')
    : path.join(root, 'bin');
  await mkdir(bin, { recursive: true });
  const version = options.version ?? '9.9.9';
  const ghPath = path.join(bin, 'gh');
  await writeFile(
    ghPath,
    `#!${process.execPath}
const args = process.argv.slice(2);
if (args[0] === '--version') {
  process.stdout.write('gh version ${version} (2026-01-01)\\n');
} else if (args[0] === 'auth') {
  if (${options.signedIn}) {
    process.stdout.write('github.com\\n  ✓ Logged in to github.com account octocat (keyring)\\n');
  } else {
    process.stderr.write('You are not logged into any GitHub hosts.\\n');
    process.exit(1);
  }
}
`,
    { mode: 0o755 },
  );
  await isolateEnv(t, options.managed ? '' : bin, dataDir);
  return { root, dataDir, bin, ghPath };
}

test('a signed-in gh is ready and reports its version, source and account', async (t) => {
  const { ghPath } = await fakeGh(t, { signedIn: true });
  const [status] = await checkConnections(CONNECTIONS, { checkUpdates: false });
  assert.deepEqual(status, {
    id: 'gh',
    name: 'GitHub CLI',
    description: CONNECTIONS[0].description,
    state: 'ready',
    path: ghPath,
    source: 'system',
    version: '9.9.9',
    account: 'octocat',
    detail: undefined,
  });
  const host = new HostService();
  const hostStatuses = await host.call('connections');
  assert.equal(hostStatuses[0].state, 'ready');
  host.close();
});

test('a signed-out gh offers in-app sign-in', async (t) => {
  await fakeGh(t, { signedIn: false, managed: true });
  const [status] = await checkConnections(CONNECTIONS, { checkUpdates: false });
  assert.equal(status.state, 'signedOut');
  assert.equal(status.source, 'managed');
  assert.equal(status.version, '9.9.9');
  assert.equal(status.canSignIn, true);
  assert.match(status.detail ?? '', /gh auth login/);
});

test('a missing executable reports install capability and fallback hint', async (t) => {
  const root = await realpath(await mkdtemp(path.join(tmpdir(), 'sift-miss-')));
  t.after(() => rm(root, { recursive: true, force: true }));
  await isolateEnv(t, '', path.join(root, 'data'));

  const status = await checkConnection(
    {
      ...CONNECTIONS[0],
      executable: 'sift-test-missing-cli',
    },
    { checkUpdates: false },
  );
  assert.equal(status.state, 'missing');
  assert.equal(status.path, undefined);
  assert.equal(status.canInstall, true);
  assert.match(status.detail ?? '', /brew install gh/);
});

test('fetchLatestGhVersion parses redirect, falls back to API, and tolerates offline errors', async () => {
  const redirectVersion = await fetchLatestGhVersion({
    fetchImpl: async () =>
      new Response(null, {
        status: 302,
        headers: {
          location: 'https://github.com/cli/cli/releases/tag/v2.106.1',
        },
      }),
  });
  assert.equal(redirectVersion, '2.106.1');

  let calls = 0;
  const apiVersion = await fetchLatestGhVersion({
    fetchImpl: async () => {
      calls++;
      if (calls === 1) return new Response(null, { status: 500 });
      return new Response(JSON.stringify({ tag_name: 'v2.107.0' }), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      });
    },
  });
  assert.equal(apiVersion, '2.107.0');

  const offline = await fetchLatestGhVersion({
    fetchImpl: async () => {
      throw new Error('network down');
    },
  });
  assert.equal(offline, undefined);
});

test('installGhRelease verifies SHA-256 checksums and installs into managed binDir', async (t) => {
  const root = await realpath(await mkdtemp(path.join(tmpdir(), 'sift-inst-')));
  t.after(() => rm(root, { recursive: true, force: true }));

  const version = '2.106.1';
  const asset = ghReleaseAsset(version);
  assert.ok(asset, 'current platform should have a gh release asset');

  // Create a genuine zip/tar.gz archive containing a fake gh executable.
  const buildDir = path.join(root, 'build');
  const binInside = path.join(buildDir, asset.dir, 'bin');
  await mkdir(binInside, { recursive: true });
  await writeFile(
    path.join(binInside, 'gh'),
    `#!${process.execPath}\nconsole.log('gh version ${version} (2026-12-01)');\n`,
    { mode: 0o755 },
  );

  const archivePath = path.join(root, asset.file);
  if (asset.archive === 'zip') {
    await execFileAsync('zip', ['-qr', archivePath, asset.dir], {
      cwd: buildDir,
    });
  } else {
    await execFileAsync('tar', ['-czf', archivePath, asset.dir], {
      cwd: buildDir,
    });
  }

  const archiveBytes = await readFile(archivePath);
  const sha256 = createHash('sha256').update(archiveBytes).digest('hex');
  const checksumsBody = `${sha256}  ${asset.file}\n`;

  const mockFetch: typeof fetch = async (input) => {
    const url = String(input);
    if (url.endsWith(`gh_${version}_checksums.txt`)) {
      return new Response(checksumsBody, { status: 200 });
    }
    if (url.endsWith(asset.file)) {
      return new Response(archiveBytes, { status: 200 });
    }
    return new Response('not found', { status: 404 });
  };

  const binDir = path.join(root, 'managed-bin');
  const installed = await installGhRelease({
    version,
    binDir,
    fetchImpl: mockFetch,
  });
  assert.equal(installed.version, version);
  assert.equal(installed.path, path.join(binDir, 'gh'));
  assert.equal(await detectConnectionSource(installed.path, binDir), 'managed');

  const { stdout } = await execFileAsync(installed.path, ['--version']);
  assert.equal(parseGhVersion(stdout), version);

  // Tampered checksum must fail closed without overwriting the binary.
  await assert.rejects(
    () =>
      installGhRelease({
        version,
        binDir: path.join(root, 'bad-bin'),
        fetchImpl: async (input) => {
          if (String(input).endsWith('checksums.txt')) {
            return new Response(`${'0'.repeat(64)}  ${asset.file}\n`, {
              status: 200,
            });
          }
          return new Response(archiveBytes, { status: 200 });
        },
      }),
    /checksum mismatch/i,
  );
});

test('outdated connections advertise updates and updateConnection refreshes status', async (t) => {
  const { bin } = await fakeGh(t, {
    signedIn: true,
    version: '2.62.0',
    managed: true,
  });

  const definition: ConnectionDefinition = {
    ...CONNECTIONS[0],
    latestVersion: async () => '2.106.1',
    update: async () => {
      await writeFile(
        path.join(bin, 'gh'),
        `#!${process.execPath}
const args = process.argv.slice(2);
if (args[0] === '--version') process.stdout.write('gh version 2.106.1 (2026-12-01)\\n');
else process.stdout.write('github.com\\n  ✓ Logged in to github.com account octocat (keyring)\\n');
`,
        { mode: 0o755 },
      );
    },
  };

  const before = await checkConnection(definition);
  assert.equal(before.updateAvailable, true);
  assert.equal(before.canUpdate, true);
  assert.equal(before.latestVersion, '2.106.1');

  const [after] = await updateConnection('gh', [definition]);
  assert.equal(after.version, '2.106.1');
  assert.equal(after.updateAvailable, undefined);
  assert.equal(after.canUpdate, undefined);
});

test('ConnectionSignInManager captures device code, waits for completion, and supports cancel', async (t) => {
  const root = await realpath(await mkdtemp(path.join(tmpdir(), 'sift-auth-')));
  t.after(() => rm(root, { recursive: true, force: true }));
  const dataDir = path.join(root, 'data');
  const bin = path.join(dataDir, 'bin');
  await mkdir(bin, { recursive: true });
  const marker = path.join(root, 'signed-in');

  await writeFile(
    path.join(bin, 'gh'),
    `#!${process.execPath}
const fs = require('node:fs');
const args = process.argv.slice(2);
if (args[0] === '--version') {
  process.stdout.write('gh version 2.106.1 (2026-12-01)\\n');
} else if (args[0] === 'auth' && args[1] === 'status') {
  if (fs.existsSync(${JSON.stringify(marker)})) {
    process.stdout.write('github.com\\n  ✓ Logged in to github.com account octocat (keyring)\\n');
  } else {
    process.stderr.write('You are not logged into any GitHub hosts.\\n');
    process.exit(1);
  }
} else if (args[0] === 'auth' && args[1] === 'login') {
  process.stderr.write('! First copy your one-time code: TEST-1234\\nOpen this URL to continue in your web browser: https://github.com/login/device\\n');
  setTimeout(() => {
    fs.writeFileSync(${JSON.stringify(marker)}, 'ok');
    process.exit(0);
  }, 80);
}
`,
    { mode: 0o755 },
  );
  await isolateEnv(t, '', dataDir);

  const def: ConnectionDefinition = {
    ...CONNECTIONS[0],
    latestVersion: async () => '2.106.1',
  };

  const manager = new ConnectionSignInManager();
  t.after(() => manager.close());

  const session = await manager.start('gh', [def]);
  assert.equal(session.code, 'TEST-1234');
  assert.equal(session.url, 'https://github.com/login/device');

  const [after] = await manager.wait(session.sessionId, [def]);
  assert.equal(after.state, 'ready');
  assert.equal(after.account, 'octocat');

  // Cancelling a second flow terminates it cleanly.
  await rm(marker);
  const cancelledSession = await manager.start('gh', [def]);
  assert.equal(manager.cancel(cancelledSession.sessionId), true);
  assert.equal(manager.cancel(cancelledSession.sessionId), false);
});
