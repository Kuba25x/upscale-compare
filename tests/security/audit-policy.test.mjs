import assert from 'node:assert/strict';
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { spawnSync } from 'node:child_process';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';
import { build } from 'esbuild';
import {
  evaluateAudit,
  parseAuditResult,
  assertNoRuntimePicomatch,
} from '../../scripts/dependency-audit-policy.mjs';

function advisory(severity = 'high', name = 'example-pkg') {
  return {
    name,
    dependency: name,
    url: `https://github.com/advisories/GHSA-test-${name}`,
    severity,
    range: '<1.0.0',
  };
}

function report(findings = {}) {
  const counts = { info: 0, low: 0, moderate: 0, high: 0, critical: 0, total: 0 };
  for (const value of Object.values(findings)) {
    counts[value.severity]++;
    counts.total++;
  }
  return {
    auditReportVersion: 2,
    vulnerabilities: findings,
    metadata: { vulnerabilities: counts },
  };
}

function finding(name, severity, via = [advisory(severity, name)]) {
  return {
    name,
    severity,
    via,
    nodes: [`node_modules/${name}`],
  };
}

test('passes a clean audit with no findings', () => {
  assert.deepEqual(evaluateAudit({ full: report(), production: report() }), {
    ok: true,
    blocked: [],
    devWarnings: [],
    moderate: [],
  });
});

for (const severity of ['high', 'critical']) {
  test(`blocks production ${severity} advisories strictly`, () => {
    const prod = report({
      zod: finding('zod', severity),
    });
    const result = evaluateAudit({ full: prod, production: prod });
    assert.equal(result.ok, false);
    assert.deepEqual(result.blocked, [
      {
        package: 'zod',
        severity,
        reason: 'Production high/critical advisories are blocked',
      },
    ]);
    assert.deepEqual(result.devWarnings, []);
  });

  test(`blocks both leaf and ancestor when a production ${severity} advisory propagates`, () => {
    const prod = report({
      leaf: finding('leaf', severity),
      parent: finding('parent', severity, ['leaf']),
    });
    const result = evaluateAudit({ full: prod, production: prod });
    assert.equal(result.ok, false);
    assert.deepEqual(result.blocked.map((row) => row.package).sort(), ['leaf', 'parent']);
  });

  test(`blocks under-reported production severity when a ${severity} cause is present`, () => {
    const prod = report({
      leaf: finding('leaf', 'moderate', [advisory(severity, 'leaf')]),
    });
    const result = evaluateAudit({ full: prod, production: prod });
    assert.equal(result.ok, false);
    assert.equal(result.blocked.length, 1);
    assert.equal(result.blocked[0].package, 'leaf');
    assert.match(result.blocked[0].reason, /lower than its high\/critical cause/);
  });

  test(`reports dev-only ${severity} findings as non-blocking warnings and leaves raw reports intact`, () => {
    const full = report({
      ws: finding('ws', severity),
      miniflare: finding('miniflare', severity, ['ws']),
      terser: finding('terser', 'moderate'),
    });
    const before = JSON.stringify(full);
    const result = evaluateAudit({ full, production: report() });
    assert.equal(result.ok, true);
    assert.deepEqual(result.blocked, []);
    assert.deepEqual(result.devWarnings, [
      { package: 'ws', severity },
      { package: 'miniflare', severity },
    ]);
    assert.deepEqual(result.moderate, ['terser']);
    assert.equal(JSON.stringify(full), before);
  });
}

test('surfaces dev-only findings with under-reported severity as non-blocking warnings', () => {
  const full = report({
    tool: finding('tool', 'moderate', [advisory('high', 'tool')]),
  });
  const result = evaluateAudit({ full, production: report() });
  assert.equal(result.ok, true);
  assert.deepEqual(result.blocked, []);
  assert.deepEqual(result.devWarnings, [{ package: 'tool', severity: 'high' }]);
  assert.deepEqual(result.moderate, []);
});

test('moderate-only findings in production or dev do not block', () => {
  const prod = report({
    'prod-mod': finding('prod-mod', 'moderate'),
  });
  const full = report({
    'prod-mod': finding('prod-mod', 'moderate'),
    'dev-mod': finding('dev-mod', 'moderate'),
  });
  const result = evaluateAudit({ full, production: prod });
  assert.equal(result.ok, true);
  assert.deepEqual(result.blocked, []);
  assert.deepEqual(result.devWarnings, []);
  assert.deepEqual(result.moderate.sort(), ['dev-mod', 'prod-mod']);
});

test('missing causes and cycles fail closed in both full and production reports', () => {
  for (const broken of [
    report({ a: finding('a', 'high', ['missing-pkg']) }),
    report({
      a: finding('a', 'high', ['b']),
      b: finding('b', 'high', ['a']),
    }),
  ]) {
    assert.throws(() => evaluateAudit({ full: broken, production: report() }));
    assert.throws(() => evaluateAudit({ full: report(), production: broken }));
  }
});

test('npm exit 1 may represent findings but malformed/network/tool failures never pass', () => {
  const valid = report({ ws: finding('ws', 'high') });
  assert.deepEqual(parseAuditResult({ status: 1, stdout: JSON.stringify(valid) }), valid);
  for (const result of [
    { status: 2, stdout: JSON.stringify(valid) },
    { status: 1, stdout: '{"error":{"code":"ENETUNREACH"}}' },
    { status: 0, stdout: '{"auditReportVersion":3}' },
    { status: 0, stdout: '{}' },
    { status: 0, stdout: 'not JSON' },
    { status: null, error: new Error('timeout'), stdout: '' },
  ])
    assert.throws(() => parseAuditResult(result));
  const broken = structuredClone(valid);
  broken.metadata.vulnerabilities.high = 0;
  assert.throws(() => evaluateAudit({ full: broken, production: report() }));
});

test('runtime package matching is path-aware and handles Windows paths', () => {
  for (const input of [
    'node_modules/picomatch/index.js',
    '../../node_modules/picomatch/lib/parse.js',
    'node_modules\\picomatch\\index.js',
  ])
    assert.throws(() => assertNoRuntimePicomatch([input]));
  assertNoRuntimePicomatch(['node_modules/picomatch-extra/index.js', 'src/lib/images.ts']);
});

test('the CLI fails closed on an audit error and removes stale decisions while preserving raw reports', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'upscale-audit-cli-err-'));
  try {
    await mkdir(join(directory, '.wrangler/security-audit'), { recursive: true });
    await writeFile(join(directory, '.wrangler/security-audit/decision.json'), 'stale pass');
    const fakeNpm = join(directory, 'npm.cjs');
    await writeFile(
      fakeNpm,
      `if (process.argv.includes('--omit=dev')) {
  process.stdout.write('{"error":{"code":"ENETUNREACH"}}');
  process.exit(1);
}
process.stdout.write(${JSON.stringify(JSON.stringify(report()))});
process.exit(0);
`,
    );
    const result = spawnSync(
      process.execPath,
      [fileURLToPath(new URL('../../scripts/audit-dependencies.mjs', import.meta.url))],
      {
        cwd: directory,
        env: { ...process.env, npm_execpath: fakeNpm },
        encoding: 'utf8',
        timeout: 10000,
      },
    );
    assert.equal(result.status, 1);
    assert.match(result.stderr, /Dependency audit gate failed closed/);
    assert.equal(
      await readFile(join(directory, '.wrangler/security-audit/full.json'), 'utf8'),
      JSON.stringify(report()),
    );
    assert.equal(
      await readFile(join(directory, '.wrangler/security-audit/production.json'), 'utf8'),
      '{"error":{"code":"ENETUNREACH"}}',
    );
    await assert.rejects(readFile(join(directory, '.wrangler/security-audit/decision.json')));
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});

test('the CLI warns on dev-only high findings without blocking and blocks on production high findings', async () => {
  const devOnly = report({ ws: finding('ws', 'high') });
  const prodHigh = report({ zod: finding('zod', 'high') });

  for (const scenario of [
    {
      full: devOnly,
      production: report(),
      expectedStatus: 0,
      stderrPattern: /Non-blocking devDependency high\/critical findings: ws \(high\)/,
    },
    {
      full: prodHigh,
      production: prodHigh,
      expectedStatus: 1,
      stderrPattern: /BLOCKED:.*"package":"zod"/,
    },
  ]) {
    const directory = await mkdtemp(join(tmpdir(), 'upscale-audit-cli-'));
    try {
      const fakeNpm = join(directory, 'npm.cjs');
      await writeFile(
        fakeNpm,
        `if (!process.argv.includes('audit')) {
  process.stderr.write('Unexpected non-audit npm command: ' + process.argv.join(' '));
  process.exit(2);
}
const isProd = process.argv.includes('--omit=dev');
const payload = isProd ? ${JSON.stringify(scenario.production)} : ${JSON.stringify(scenario.full)};
process.stdout.write(JSON.stringify(payload));
process.exit(payload.metadata.vulnerabilities.total ? 1 : 0);
`,
      );
      const result = spawnSync(
        process.execPath,
        [fileURLToPath(new URL('../../scripts/audit-dependencies.mjs', import.meta.url))],
        {
          cwd: directory,
          env: { ...process.env, npm_execpath: fakeNpm },
          encoding: 'utf8',
          timeout: 10000,
        },
      );
      assert.equal(result.status, scenario.expectedStatus);
      assert.match(result.stderr, scenario.stderrPattern);
      const decision = JSON.parse(
        await readFile(join(directory, '.wrangler/security-audit/decision.json'), 'utf8'),
      );
      assert.equal(decision.ok, scenario.expectedStatus === 0);
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  }
});

test('the Cloudflare Worker build does not include picomatch', async () => {
  const result = await build({
    entryPoints: ['worker/src/index.ts'],
    bundle: true,
    write: false,
    metafile: true,
    format: 'esm',
    platform: 'browser',
    target: 'es2022',
    external: ['cloudflare:*'],
  });
  assertNoRuntimePicomatch(Object.keys(result.metafile.inputs));
});
