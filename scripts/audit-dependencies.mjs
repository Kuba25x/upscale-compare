import { spawnSync } from 'node:child_process';
import { mkdir, rm, writeFile } from 'node:fs/promises';
import { evaluateAudit, parseAuditResult } from './dependency-audit-policy.mjs';

const directory = '.wrangler/security-audit';
const npmCache = '.wrangler/security-audit-npm-cache';
await rm(directory, { recursive: true, force: true });
await mkdir(directory, { recursive: true });
try {
  const npm = process.env.npm_execpath;
  if (!npm) throw new Error('Run this gate through npm run audit:dependencies');
  const run = (args) =>
    spawnSync(process.execPath, [npm, ...args, '--cache', npmCache], {
      encoding: 'utf8',
      timeout: 60000,
      maxBuffer: 20 * 1024 * 1024,
    });
  const reports = {};
  for (const [name, selection] of [
    ['full', '--include=dev'],
    ['production', '--omit=dev'],
  ]) {
    const result = run(['audit', '--json', selection]);
    // Preserve the complete original report, including dev-only and moderate rows.
    await writeFile(`${directory}/${name}.json`, result.stdout || '');
    reports[name] = parseAuditResult(result);
  }
  const result = evaluateAudit({
    full: reports.full,
    production: reports.production,
  });
  await writeFile(
    `${directory}/decision.json`,
    JSON.stringify(
      {
        ...result,
        checkedAt: new Date().toISOString(),
      },
      null,
      2,
    ) + '\n',
  );
  console.log(`Raw npm audit: ${JSON.stringify(reports.full.metadata.vulnerabilities)}`);
  console.log(`Production audit: ${JSON.stringify(reports.production.metadata.vulnerabilities)}`);
  if (result.devWarnings.length) {
    console.warn(
      `Non-blocking devDependency high/critical findings: ${result.devWarnings.map((item) => `${item.package} (${item.severity})`).join(', ')}`,
    );
  }
  console.log(`Moderate findings (non-blocking): ${result.moderate.join(', ') || 'none'}`);
  for (const finding of result.blocked) console.error(`BLOCKED: ${JSON.stringify(finding)}`);
  console.log(`Full, production and decision reports: ${directory}/`);
  if (!result.ok) process.exitCode = 1;
} catch (error) {
  console.error(`Dependency audit gate failed closed: ${error.message}`);
  process.exitCode = 1;
} finally {
  await rm(npmCache, { recursive: true, force: true });
}
