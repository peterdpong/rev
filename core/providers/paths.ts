import { realpath, lstat } from 'node:fs/promises';
import path from 'node:path';

export async function writablePath(cwd: string, file: unknown) {
  if (typeof file !== 'string' || !file) {
    return false;
  }
  const root = await realpath(cwd);
  let current = path.resolve(cwd, file);
  // Resolve the existing ancestor too, so a new file beneath a symlink cannot
  // escape the checkout. Refuse .git even when it is an in-checkout directory.
  const relative = path.relative(cwd, current);
  if (relative.split(path.sep).includes('.git')) {
    return false;
  }
  for (;;) {
    try {
      const actual = await realpath(current);
      const rel = path.relative(root, actual);
      return (
        rel !== '..' &&
        !rel.startsWith('..' + path.sep) &&
        !path.isAbsolute(rel) &&
        !rel.split(path.sep).includes('.git')
      );
    } catch (error: any) {
      if (error.code !== 'ENOENT' || path.dirname(current) === current) {
        return false;
      }
      try {
        if ((await lstat(current)).isSymbolicLink()) {
          return false;
        }
      } catch (missing: any) {
        if (missing.code !== 'ENOENT') {
          return false;
        }
      }
      current = path.dirname(current);
    }
  }
}

const PATH_KEYS = [
  'file_path',
  'filePath',
  'path',
  'target_file',
  'targetFile',
  'destination',
  'grantRoot',
] as const;

export function extractFilePaths(
  input: unknown,
  locations?: ReadonlyArray<{ path?: unknown }>,
): string[] {
  const found: string[] = [];
  const push = (value: unknown) => {
    if (typeof value === 'string' && value) {
      found.push(value);
    }
  };
  if (Array.isArray(locations)) {
    for (const location of locations) {
      push(location?.path);
    }
  }
  if (input && typeof input === 'object') {
    const record = input as Record<string, unknown>;
    for (const key of PATH_KEYS) {
      push(record[key]);
    }
    if (Array.isArray(record.paths)) {
      for (const entry of record.paths) {
        push(entry);
      }
    }
    if (Array.isArray(record.changes)) {
      for (const change of record.changes) {
        if (change && typeof change === 'object') {
          push((change as Record<string, unknown>).path);
        }
      }
    }
    if (Array.isArray(record.files)) {
      for (const file of record.files) {
        if (typeof file === 'string') {
          push(file);
        } else if (file && typeof file === 'object') {
          push((file as Record<string, unknown>).path);
        }
      }
    }
  }
  return [...new Set(found)];
}

export async function checkWritablePaths(
  cwd: string,
  paths: readonly string[],
): Promise<{ ok: true } | { ok: false; blockedPath: string }> {
  for (const candidate of paths) {
    if (!(await writablePath(cwd, candidate))) {
      return { ok: false, blockedPath: candidate };
    }
  }
  return { ok: true };
}
