import assert from 'node:assert/strict';
import { chmod, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const installer = fileURLToPath(
  new URL('../../scripts/ci-install-playwright.sh', import.meta.url),
);

test('retries timed-out dependency installation without losing its exit status', async () => {
  const tempDir = await mkdtemp(path.join(os.tmpdir(), 'playwright-installer-'));
  const binDir = path.join(tempDir, 'bin');
  const cacheDir = path.join(tempDir, 'apt-cache');
  const callsFile = path.join(tempDir, 'timeout-calls');
  await mkdir(binDir);

  const installStub = `#!/bin/sh
if [ "$1" = "tee" ]; then
  cat >/dev/null
  exit 0
fi
if [ "$1" = "env" ]; then
  shift
  exec env "$@"
fi
exit 0
`;
  const npxStub = `#!/bin/sh
exit 0
`;
  const timeoutStub = `#!/bin/sh
printf '%s\\n' "$*" >> "$TIMEOUT_CALLS"
if [ "$1" = "--foreground" ]; then
  exit 98
fi
count=$(wc -l < "$TIMEOUT_CALLS")
if [ "$count" = "1" ]; then
  exit 124
fi
exit 0
`;

  try {
    for (const [name, content] of [
      ['sudo', installStub],
      ['npx', npxStub],
      ['timeout', timeoutStub],
    ]) {
      const file = path.join(binDir, name);
      await writeFile(file, content);
      await chmod(file, 0o755);
    }

    const result = spawnSync('bash', [installer, 'chromium'], {
      encoding: 'utf8',
      env: {
        ...process.env,
        PATH: `${binDir}${path.delimiter}${process.env.PATH}`,
        PLAYWRIGHT_APT_CACHE_DIR: cacheDir,
        PLAYWRIGHT_DEPS_TIMEOUT_SECS: '1',
        PLAYWRIGHT_DEPS_RETRY_TIMEOUT_SECS: '2',
        TIMEOUT_CALLS: callsFile,
      },
    });

    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stderr, /exit 124\); retrying/);
    const timeoutCalls = (await readFile(callsFile, 'utf8')).trim().split('\n');
    assert.equal(timeoutCalls.length, 2);
    assert.ok(timeoutCalls.every((call) => !call.split(' ').includes('--foreground')));
    assert.match(timeoutCalls[0], /--kill-after=15s 1s npx playwright install-deps chromium$/);
    assert.match(timeoutCalls[1], /--kill-after=15s 2s npx playwright install-deps chromium$/);
  } finally {
    await rm(tempDir, { recursive: true, force: true });
  }
});
