import { execFile, spawn, type ChildProcess } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import {
  access,
  chmod,
  constants,
  mkdir,
  mkdtemp,
  realpath,
  rename,
  rm,
  writeFile,
} from 'node:fs/promises';
import { homedir } from 'node:os';
import path from 'node:path';

export type ConnectionState = 'ready' | 'signedOut' | 'missing' | 'error';

export type ConnectionSource = 'managed' | 'homebrew' | 'system';

export type ConnectionStatus = {
  id: string;
  name: string;
  description: string;
  state: ConnectionState;
  path?: string;
  source?: ConnectionSource;
  version?: string;
  latestVersion?: string;
  updateAvailable?: boolean;
  canInstall?: boolean;
  canUpdate?: boolean;
  canSignIn?: boolean;
  account?: string;
  detail?: string;
};

export type ConnectionSignInSession = {
  sessionId: string;
  id: string;
  code: string;
  url: string;
};

type Output = { code: number; stdout: string; stderr: string };

type Auth = { signedIn: boolean; account?: string; detail?: string };

export type CheckConnectionsOptions = {
  refresh?: boolean;
  checkUpdates?: boolean;
};

export type ConnectionDefinition = {
  id: string;
  name: string;
  description: string;
  executable: string;
  versionArgs: string[];
  parseVersion: (output: string) => string | undefined;
  installHint: string;
  auth?: (executable: string) => Promise<Auth>;
  latestVersion?: (options?: {
    force?: boolean;
  }) => Promise<string | undefined>;
  install?: (options?: { version?: string }) => Promise<void>;
  update?: (context: {
    path: string;
    source: ConnectionSource;
    latestVersion?: string;
  }) => Promise<void>;
  signIn?: (executable: string) => SpawnedSignIn;
};

type SpawnedSignIn = {
  child: ChildProcess;
  defaultUrl: string;
};

const TIMEOUT_MS = 5000;
const INSTALL_TIMEOUT_MS = 120_000;
const LATEST_CHECK_TIMEOUT_MS = 4000;
const LATEST_CACHE_TTL_MS = 10 * 60 * 1000;
const SIGN_IN_START_TIMEOUT_MS = 15_000;
const SIGN_IN_WAIT_TIMEOUT_MS = 120_000;

const GH_RELEASES_LATEST_URL = 'https://github.com/cli/cli/releases/latest';
const GH_RELEASES_API_URL =
  'https://api.github.com/repos/cli/cli/releases/latest';
const GH_RELEASES_DOWNLOAD_BASE =
  'https://github.com/cli/cli/releases/download';
const GH_DEVICE_URL = 'https://github.com/login/device';

let ghLatestCache: { version: string; fetchedAt: number } | undefined;

export function clearLatestVersionCache() {
  ghLatestCache = undefined;
}

export function managedBinDir(): string {
  const dataDir =
    process.env.SIFT_DATA_DIR?.trim() || path.join(homedir(), '.sift');
  return path.join(dataDir, 'bin');
}

function run(
  executable: string,
  args: string[],
  timeout = TIMEOUT_MS,
): Promise<Output> {
  return new Promise((resolve, reject) => {
    execFile(
      executable,
      args,
      {
        timeout,
        encoding: 'utf8',
        env: { ...process.env, NO_COLOR: '1' },
      },
      (error, stdout, stderr) => {
        if (error && typeof error.code !== 'number') {
          reject(error);
          return;
        }
        resolve({
          code: typeof error?.code === 'number' ? error.code : 0,
          stdout,
          stderr,
        });
      },
    );
  });
}

export async function findExecutable(
  name: string,
  searchPath?: string,
): Promise<string | undefined> {
  const dirs =
    searchPath !== undefined
      ? searchPath.split(path.delimiter)
      : [managedBinDir(), ...(process.env.PATH || '').split(path.delimiter)];
  const seen = new Set<string>();
  for (const dir of dirs) {
    if (!dir || seen.has(dir)) continue;
    seen.add(dir);
    const candidate = path.join(dir, name);
    try {
      await access(candidate, constants.X_OK);
      return candidate;
    } catch {}
  }
  return undefined;
}

export async function detectConnectionSource(
  executablePath: string,
  binDir = managedBinDir(),
): Promise<ConnectionSource> {
  const resolvedExecutable = await realpath(executablePath).catch(() =>
    path.resolve(executablePath),
  );
  const resolvedBinDir = await realpath(binDir).catch(() =>
    path.resolve(binDir),
  );
  const relative = path.relative(resolvedBinDir, resolvedExecutable);
  if (relative && !relative.startsWith('..') && !path.isAbsolute(relative)) {
    return 'managed';
  }
  if (
    resolvedExecutable.includes(`${path.sep}Cellar${path.sep}`) ||
    executablePath.startsWith('/opt/homebrew/bin/')
  ) {
    return 'homebrew';
  }
  return 'system';
}

export function parseGhVersion(output: string) {
  return /gh version (\S+)/.exec(output)?.[1];
}

export function parseGhAuth(output: Output): Auth {
  const text = `${output.stdout}\n${output.stderr}`;
  const account = /Logged in to \S+ (?:account|as) ([^\s(]+)/.exec(text)?.[1];
  if (output.code === 0 && account) {
    return { signedIn: true, account };
  }
  return { signedIn: false, detail: 'Run gh auth login in a terminal.' };
}

function parseSemver(raw: string): {
  core: [number, number, number];
  prerelease: string;
} | null {
  const cleaned = raw.trim().replace(/^v/i, '').split('+')[0];
  const [corePart, ...preParts] = cleaned.split('-');
  const segments = corePart.split('.');
  if (segments.length < 2) return null;
  const nums = segments.slice(0, 3).map((part) => Number(part));
  if (nums.some((n) => !Number.isInteger(n) || n < 0)) return null;
  return {
    core: [nums[0], nums[1], nums[2] ?? 0],
    prerelease: preParts.join('-'),
  };
}

export function compareVersions(a: string, b: string): number {
  const left = parseSemver(a);
  const right = parseSemver(b);
  if (!left || !right) {
    return a.localeCompare(b);
  }
  for (let i = 0; i < 3; i++) {
    if (left.core[i] !== right.core[i]) {
      return left.core[i] < right.core[i] ? -1 : 1;
    }
  }
  if (left.prerelease === right.prerelease) return 0;
  if (!left.prerelease) return 1;
  if (!right.prerelease) return -1;
  return left.prerelease.localeCompare(right.prerelease);
}

export type GhReleaseAsset = {
  file: string;
  dir: string;
  archive: 'zip' | 'tar.gz';
};

export function ghReleaseAsset(
  version: string,
  platform: NodeJS.Platform = process.platform,
  arch: string = process.arch,
): GhReleaseAsset | undefined {
  const clean = version.replace(/^v/i, '');
  const ghArch =
    arch === 'arm64' ? 'arm64' : arch === 'x64' ? 'amd64' : undefined;
  if (!ghArch) return undefined;

  if (platform === 'darwin') {
    const dir = `gh_${clean}_macOS_${ghArch}`;
    return { file: `${dir}.zip`, dir, archive: 'zip' };
  }
  if (platform === 'linux') {
    const dir = `gh_${clean}_linux_${ghArch}`;
    return { file: `${dir}.tar.gz`, dir, archive: 'tar.gz' };
  }
  return undefined;
}

export function parseChecksums(text: string): Map<string, string> {
  const map = new Map<string, string>();
  for (const line of text.split(/\r?\n/)) {
    const match = /^\s*([a-f0-9]{64})\s+\*?(.+?)\s*$/i.exec(line);
    if (match) {
      map.set(match[2], match[1].toLowerCase());
    }
  }
  return map;
}

export async function fetchLatestGhVersion(options?: {
  force?: boolean;
  fetchImpl?: typeof fetch;
  releaseUrl?: string;
  apiUrl?: string;
}): Promise<string | undefined> {
  const custom = Boolean(
    options?.fetchImpl || options?.releaseUrl || options?.apiUrl,
  );
  if (
    !custom &&
    !options?.force &&
    ghLatestCache &&
    Date.now() - ghLatestCache.fetchedAt < LATEST_CACHE_TTL_MS
  ) {
    return ghLatestCache.version;
  }

  const fetchImpl = options?.fetchImpl ?? fetch;
  const releaseUrl = options?.releaseUrl ?? GH_RELEASES_LATEST_URL;
  const apiUrl = options?.apiUrl ?? GH_RELEASES_API_URL;

  try {
    const head = await fetchImpl(releaseUrl, {
      method: 'HEAD',
      redirect: 'manual',
      signal: AbortSignal.timeout(LATEST_CHECK_TIMEOUT_MS),
    });
    const location = head.headers.get('location') ?? '';
    const fromRedirect = /\/tag\/v?(\d+\.\d+\.\d+(?:[-+][^\s/]+)?)$/.exec(
      location,
    )?.[1];
    if (fromRedirect) {
      if (!custom) {
        ghLatestCache = { version: fromRedirect, fetchedAt: Date.now() };
      }
      return fromRedirect;
    }
  } catch {}

  try {
    const res = await fetchImpl(apiUrl, {
      headers: { Accept: 'application/vnd.github+json' },
      signal: AbortSignal.timeout(LATEST_CHECK_TIMEOUT_MS),
    });
    if (!res.ok) return undefined;
    const data = (await res.json()) as { tag_name?: unknown };
    if (typeof data.tag_name === 'string') {
      const version = data.tag_name.replace(/^v/i, '');
      if (parseSemver(version)) {
        if (!custom) {
          ghLatestCache = { version, fetchedAt: Date.now() };
        }
        return version;
      }
    }
  } catch {}

  return undefined;
}

export async function installGhRelease(options?: {
  version?: string;
  binDir?: string;
  downloadBaseUrl?: string;
  fetchImpl?: typeof fetch;
  platform?: NodeJS.Platform;
  arch?: string;
}): Promise<{ path: string; version: string }> {
  const fetchImpl = options?.fetchImpl ?? fetch;
  const version = (
    options?.version ?? (await fetchLatestGhVersion({ force: true, fetchImpl }))
  )?.replace(/^v/i, '');
  if (!version) {
    throw new Error(
      'Could not reach GitHub Releases to determine the latest GitHub CLI version.',
    );
  }

  const platform = options?.platform ?? process.platform;
  const arch = options?.arch ?? process.arch;
  const asset = ghReleaseAsset(version, platform, arch);
  if (!asset) {
    throw new Error(
      `Automatic GitHub CLI install is not supported on ${platform}/${arch}.`,
    );
  }

  const baseUrl = (
    options?.downloadBaseUrl ?? GH_RELEASES_DOWNLOAD_BASE
  ).replace(/\/$/, '');
  const checksumsUrl = `${baseUrl}/v${version}/gh_${version}_checksums.txt`;
  const archiveUrl = `${baseUrl}/v${version}/${asset.file}`;

  const [checksumsRes, archiveRes] = await Promise.all([
    fetchImpl(checksumsUrl, {
      signal: AbortSignal.timeout(INSTALL_TIMEOUT_MS),
    }),
    fetchImpl(archiveUrl, { signal: AbortSignal.timeout(INSTALL_TIMEOUT_MS) }),
  ]);

  if (!checksumsRes.ok) {
    throw new Error(
      `Failed to download GitHub CLI checksums (HTTP ${checksumsRes.status}).`,
    );
  }
  if (!archiveRes.ok) {
    throw new Error(
      `Failed to download GitHub CLI ${version} (HTTP ${archiveRes.status}).`,
    );
  }

  const checksums = parseChecksums(await checksumsRes.text());
  const expectedHash = checksums.get(asset.file);
  if (!expectedHash) {
    throw new Error(
      `Missing SHA-256 checksum for ${asset.file} in release manifest.`,
    );
  }

  const archiveBytes = Buffer.from(await archiveRes.arrayBuffer());
  const actualHash = createHash('sha256').update(archiveBytes).digest('hex');
  if (actualHash !== expectedHash) {
    throw new Error(
      `SHA-256 checksum mismatch for ${asset.file}. Refusing to install.`,
    );
  }

  const binDir = options?.binDir ?? managedBinDir();
  await mkdir(binDir, { recursive: true });
  const stageDir = await mkdtemp(path.join(binDir, '.gh-install-'));

  try {
    const archivePath = path.join(stageDir, asset.file);
    await writeFile(archivePath, archiveBytes);

    const extract =
      asset.archive === 'zip'
        ? await run('unzip', ['-oq', archivePath, '-d', stageDir], 30_000)
        : await run('tar', ['-xzf', archivePath, '-C', stageDir], 30_000);
    if (extract.code !== 0) {
      throw new Error(
        extract.stderr.trim() ||
          `Failed to extract ${asset.file} (exit ${extract.code}).`,
      );
    }

    const extractedBin = path.join(stageDir, asset.dir, 'bin', 'gh');
    await access(extractedBin, constants.F_OK);
    await chmod(extractedBin, 0o755);

    const destination = path.join(binDir, 'gh');
    await rename(extractedBin, destination);
    return { path: destination, version };
  } finally {
    await rm(stageDir, { recursive: true, force: true });
  }
}

async function updateGh(context: {
  path: string;
  source: ConnectionSource;
  latestVersion?: string;
}): Promise<void> {
  if (context.source === 'homebrew') {
    const brew = await findExecutable('brew');
    if (brew) {
      const result = await run(brew, ['upgrade', 'gh'], INSTALL_TIMEOUT_MS);
      if (result.code !== 0) {
        const message = (result.stderr || result.stdout).trim();
        throw new Error(
          message || `brew upgrade gh exited with ${result.code}.`,
        );
      }
      return;
    }
  }
  await installGhRelease({ version: context.latestVersion });
}

export const CONNECTIONS: ConnectionDefinition[] = [
  {
    id: 'gh',
    name: 'GitHub CLI',
    description: 'Pull requests',
    executable: 'gh',
    versionArgs: ['--version'],
    parseVersion: parseGhVersion,
    installHint: 'Install it with brew install gh.',
    auth: async (executable) =>
      parseGhAuth(
        await run(executable, ['auth', 'status', '--hostname', 'github.com']),
      ),
    latestVersion: (options) => fetchLatestGhVersion(options),
    install: async (options) => {
      await installGhRelease(options);
    },
    update: updateGh,
    signIn: (executable) => ({
      child: spawn(
        executable,
        [
          'auth',
          'login',
          '--hostname',
          'github.com',
          '--git-protocol',
          'https',
          '--web',
          '--skip-ssh-key',
        ],
        {
          env: { ...process.env, GH_BROWSER: 'true', NO_COLOR: '1' },
          stdio: ['ignore', 'pipe', 'pipe'],
        },
      ),
      defaultUrl: GH_DEVICE_URL,
    }),
  },
];

export async function checkConnection(
  definition: ConnectionDefinition,
  options?: CheckConnectionsOptions,
): Promise<ConnectionStatus> {
  const base = {
    id: definition.id,
    name: definition.name,
    description: definition.description,
  };
  const latestPromise =
    options?.checkUpdates !== false && definition.latestVersion
      ? definition
          .latestVersion({ force: options?.refresh })
          .catch(() => undefined)
      : Promise.resolve(undefined);

  const executable = await findExecutable(definition.executable);
  if (!executable) {
    const latestVersion = await latestPromise;
    return {
      ...base,
      state: 'missing',
      ...(latestVersion ? { latestVersion } : {}),
      canInstall: Boolean(definition.install),
      detail: definition.installHint,
    };
  }
  try {
    const [output, source, latestVersion] = await Promise.all([
      run(executable, definition.versionArgs),
      detectConnectionSource(executable),
      latestPromise,
    ]);
    const version = definition.parseVersion(
      `${output.stdout}\n${output.stderr}`,
    );
    const updateAvailable = Boolean(
      version && latestVersion && compareVersions(version, latestVersion) < 0,
    );
    const canUpdate =
      updateAvailable && Boolean(definition.update || definition.install);

    if (!definition.auth) {
      return {
        ...base,
        state: 'ready',
        path: executable,
        source,
        version,
        ...(latestVersion ? { latestVersion } : {}),
        ...(updateAvailable ? { updateAvailable } : {}),
        ...(canUpdate ? { canUpdate } : {}),
      };
    }
    const auth = await definition.auth(executable);
    return {
      ...base,
      state: auth.signedIn ? 'ready' : 'signedOut',
      path: executable,
      source,
      version,
      ...(latestVersion ? { latestVersion } : {}),
      ...(updateAvailable ? { updateAvailable } : {}),
      ...(canUpdate ? { canUpdate } : {}),
      ...(!auth.signedIn && definition.signIn ? { canSignIn: true } : {}),
      account: auth.account,
      detail: auth.detail,
    };
  } catch (error) {
    return {
      ...base,
      state: 'error',
      path: executable,
      detail: error instanceof Error ? error.message : String(error),
    };
  }
}

export function checkConnections(
  definitions = CONNECTIONS,
  options?: CheckConnectionsOptions,
) {
  return Promise.all(
    definitions.map((definition) => checkConnection(definition, options)),
  );
}

function findDefinition(
  id: string,
  definitions: ConnectionDefinition[],
): ConnectionDefinition {
  const definition = definitions.find((item) => item.id === id);
  if (!definition) {
    throw new Error(`Unknown connection "${id}".`);
  }
  return definition;
}

export async function installConnection(
  id: string,
  definitions = CONNECTIONS,
): Promise<ConnectionStatus[]> {
  const definition = findDefinition(id, definitions);
  if (!definition.install) {
    throw new Error(`${definition.name} cannot be installed automatically.`);
  }
  await definition.install();
  return checkConnections(definitions, { refresh: true });
}

export async function updateConnection(
  id: string,
  definitions = CONNECTIONS,
): Promise<ConnectionStatus[]> {
  const definition = findDefinition(id, definitions);
  const updater = definition.update;
  const installer = definition.install;
  if (!updater && !installer) {
    throw new Error(`${definition.name} cannot be updated automatically.`);
  }
  const current = await checkConnection(definition, { refresh: true });
  if (updater && current.path && current.source) {
    await updater({
      path: current.path,
      source: current.source,
      latestVersion: current.latestVersion,
    });
  } else if (installer) {
    await installer({ version: current.latestVersion });
  }
  return checkConnections(definitions, { refresh: true });
}

type ActiveSignIn = {
  sessionId: string;
  id: string;
  child: ChildProcess;
  state: { cancelled: boolean };
  done: Promise<void>;
};

export function parseDeviceCodePrompt(
  output: string,
  defaultUrl: string,
): { code: string; url: string } | undefined {
  const code = /one-time code:\s*([A-Z0-9]{4}-[A-Z0-9]{4}|\S+)/i.exec(
    output,
  )?.[1];
  if (!code) return undefined;
  const url = /(https:\/\/[^\s]+)/.exec(output)?.[1] ?? defaultUrl;
  return { code, url };
}

export class ConnectionSignInManager {
  private sessions = new Map<string, ActiveSignIn>();

  async start(
    id: string,
    definitions = CONNECTIONS,
  ): Promise<ConnectionSignInSession> {
    const definition = findDefinition(id, definitions);
    if (!definition.signIn) {
      throw new Error(`${definition.name} does not support in-app sign-in.`);
    }
    const executable = await findExecutable(definition.executable);
    if (!executable) {
      throw new Error(`Install ${definition.name} before signing in.`);
    }

    // Cancel any existing sign-in flow for the same tool.
    for (const existing of [...this.sessions.values()]) {
      if (existing.id === id) {
        this.cancel(existing.sessionId);
      }
    }

    const { child, defaultUrl } = definition.signIn(executable);
    const sessionId = randomUUID();
    let combined = '';
    let stderr = '';
    const state = { cancelled: false };

    const done = new Promise<void>((resolve, reject) => {
      child.on('error', (error) => {
        this.sessions.delete(sessionId);
        reject(error);
      });
      child.on('close', (code) => {
        this.sessions.delete(sessionId);
        if (state.cancelled) {
          resolve();
          return;
        }
        if (code === 0) {
          resolve();
          return;
        }
        reject(
          new Error(
            stderr.trim() ||
              combined.trim() ||
              `${definition.name} sign-in failed (exit ${code ?? 'unknown'}).`,
          ),
        );
      });
    });
    // Prevent unhandled rejections if the caller cancels or never calls wait().
    done.catch(() => {});

    const session: ActiveSignIn = {
      sessionId,
      id,
      child,
      state,
      done,
    };
    this.sessions.set(sessionId, session);

    const prompt = await new Promise<{ code: string; url: string }>(
      (resolve, reject) => {
        let settled = false;
        const finish = (fn: () => void) => {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          fn();
        };
        const timer = setTimeout(() => {
          finish(() => {
            state.cancelled = true;
            child.kill('SIGTERM');
            this.sessions.delete(sessionId);
            reject(
              new Error(
                `Timed out waiting for ${definition.name} to start sign-in.`,
              ),
            );
          });
        }, SIGN_IN_START_TIMEOUT_MS);

        const onChunk = (chunk: Buffer, isErr: boolean) => {
          const text = chunk.toString('utf8');
          combined += text;
          if (isErr) stderr += text;
          const parsed = parseDeviceCodePrompt(combined, defaultUrl);
          if (parsed) {
            finish(() => resolve(parsed));
          }
        };

        child.stdout?.on('data', (chunk: Buffer) => onChunk(chunk, false));
        child.stderr?.on('data', (chunk: Buffer) => onChunk(chunk, true));
        child.on('error', (error) => finish(() => reject(error)));
        child.on('close', (code) =>
          finish(() =>
            reject(
              new Error(
                stderr.trim() ||
                  combined.trim() ||
                  `${definition.name} sign-in exited before showing a code (${code ?? 'unknown'}).`,
              ),
            ),
          ),
        );
      },
    );

    return { sessionId, id, code: prompt.code, url: prompt.url };
  }

  async wait(
    sessionId: string,
    definitions = CONNECTIONS,
    timeoutMs = SIGN_IN_WAIT_TIMEOUT_MS,
  ): Promise<ConnectionStatus[]> {
    const session = this.sessions.get(sessionId);
    if (!session) {
      return checkConnections(definitions, { checkUpdates: false });
    }
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      await Promise.race([
        session.done,
        new Promise<never>((_, reject) => {
          timer = setTimeout(() => {
            this.cancel(sessionId);
            reject(
              new Error(
                'Timed out waiting for sign-in to finish. Try signing in again.',
              ),
            );
          }, timeoutMs);
        }),
      ]);
    } finally {
      if (timer) clearTimeout(timer);
    }
    return checkConnections(definitions, { refresh: true });
  }

  cancel(sessionId: string): boolean {
    const session = this.sessions.get(sessionId);
    if (!session) return false;
    session.state.cancelled = true;
    this.sessions.delete(sessionId);
    try {
      session.child.kill('SIGTERM');
    } catch {}
    return true;
  }

  close() {
    for (const sessionId of [...this.sessions.keys()]) {
      this.cancel(sessionId);
    }
  }
}
