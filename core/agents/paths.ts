import { realpath, lstat } from 'node:fs/promises';
import path from 'node:path';

export async function writablePath(cwd: string, file?: string) {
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
  let actual: string | null = null;
  while (actual === null) {
    try {
      actual = await realpath(current);
    } catch (error: any) {
      const parent = path.dirname(current);
      if (error.code !== 'ENOENT' || parent === current) {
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
      current = parent;
    }
  }
  const rel = path.relative(root, actual);
  return (
    rel !== '..' &&
    !rel.startsWith('..' + path.sep) &&
    !path.isAbsolute(rel) &&
    !rel.split(path.sep).includes('.git')
  );
}

export type FilePathLocation = { path?: string };

export type FilePathInput = {
  file_path?: string;
  filePath?: string;
  path?: string;
  target_file?: string;
  targetFile?: string;
  destination?: string;
  grantRoot?: string;
  paths?: readonly string[];
  changes?: readonly FilePathLocation[];
  files?: ReadonlyArray<string | FilePathLocation>;
};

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
  input?: FilePathInput | null,
  locations?: readonly FilePathLocation[],
): string[] {
  const found: string[] = [];
  const push = (value?: string) => {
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
    for (const key of PATH_KEYS) {
      push(input[key]);
    }
    if (Array.isArray(input.paths)) {
      for (const entry of input.paths) {
        push(entry);
      }
    }
    if (Array.isArray(input.changes)) {
      for (const change of input.changes) {
        if (change && typeof change === 'object') {
          push(change.path);
        }
      }
    }
    if (Array.isArray(input.files)) {
      for (const file of input.files) {
        if (typeof file === 'string') {
          push(file);
        } else if (file && typeof file === 'object') {
          push(file.path);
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
