const severities = ['info', 'low', 'moderate', 'high', 'critical'];
const serious = (severity) => severity === 'high' || severity === 'critical';

function validateReport(report) {
  if (
    !report ||
    report.error ||
    report.auditReportVersion !== 2 ||
    !report.vulnerabilities ||
    typeof report.vulnerabilities !== 'object' ||
    Array.isArray(report.vulnerabilities) ||
    !report.metadata?.vulnerabilities
  )
    throw new Error('Missing, failed or unsupported npm audit report');
  const counts = Object.fromEntries(severities.map((severity) => [severity, 0]));
  for (const [name, finding] of Object.entries(report.vulnerabilities)) {
    if (
      !finding ||
      finding.name !== name ||
      !severities.includes(finding.severity) ||
      !Array.isArray(finding.via) ||
      !Array.isArray(finding.nodes) ||
      !finding.nodes.every((node) => typeof node === 'string')
    )
      throw new Error(`Malformed audit finding: ${name}`);
    counts[finding.severity]++;
    for (const via of finding.via) {
      if (typeof via === 'string') {
        if (!Object.hasOwn(report.vulnerabilities, via))
          throw new Error(`Missing audit cause: ${name} -> ${via}`);
      } else if (
        !via ||
        !severities.includes(via.severity) ||
        typeof via.name !== 'string' ||
        typeof via.url !== 'string'
      ) {
        throw new Error(`Malformed audit advisory in ${name}`);
      }
    }
  }
  for (const severity of severities)
    if (report.metadata.vulnerabilities[severity] !== counts[severity])
      throw new Error(`Inconsistent audit counts for ${severity}`);
  return report.vulnerabilities;
}

function collectCauses(findings) {
  const memo = new Map();
  function causes(name, trail = new Set()) {
    if (trail.has(name) || trail.size > 64)
      throw new Error(`Cyclic or excessive audit cause graph: ${name}`);
    if (memo.has(name)) return memo.get(name);
    const advisories = new Map();
    for (const via of findings[name].via) {
      if (typeof via === 'string') {
        for (const [key, value] of causes(via, new Set([...trail, name])))
          advisories.set(key, value);
      } else {
        advisories.set(
          JSON.stringify([via.name, via.dependency, via.url, via.severity, via.range]),
          via,
        );
      }
    }
    memo.set(name, advisories);
    return advisories;
  }
  return causes;
}

export function parseAuditResult(result) {
  // npm uses 1 for findings and for some registry failures; JSON/schema decide.
  if (result.error || ![0, 1].includes(result.status))
    throw new Error('npm audit process failed or timed out');
  const report = JSON.parse(result.stdout);
  validateReport(report);
  return report;
}

export function evaluateAudit({ full, production }) {
  const fullFindings = validateReport(full);
  const productionFindings = validateReport(production);
  const fullCauses = collectCauses(fullFindings);
  const productionCauses = collectCauses(productionFindings);

  const blocked = [];
  const devWarnings = [];
  const moderate = [];

  for (const finding of Object.values(productionFindings)) {
    const highCauses = [...productionCauses(finding.name).values()].filter((advisory) =>
      serious(advisory.severity),
    );
    if (serious(finding.severity)) {
      blocked.push({
        package: finding.name,
        severity: finding.severity,
        reason: 'Production high/critical advisories are blocked',
      });
    } else if (highCauses.length) {
      blocked.push({
        package: finding.name,
        severity: finding.severity,
        reason: 'Reported production severity is lower than its high/critical cause',
      });
    }
  }

  for (const finding of Object.values(fullFindings)) {
    const highCauses = [...fullCauses(finding.name).values()].filter((advisory) =>
      serious(advisory.severity),
    );
    const isProduction = Object.hasOwn(productionFindings, finding.name);
    if (serious(finding.severity) || highCauses.length) {
      if (!isProduction) {
        devWarnings.push({
          package: finding.name,
          severity: serious(finding.severity) ? finding.severity : 'high',
        });
      }
    } else if (finding.severity === 'moderate') {
      moderate.push(finding.name);
    }
  }

  return { ok: blocked.length === 0, blocked, devWarnings, moderate };
}

export function assertNoRuntimePicomatch(sources) {
  if (
    !Array.isArray(sources) ||
    sources.some((source) => /(?:^|[/\\])node_modules[/\\]picomatch(?:[/\\]|$)/.test(source))
  )
    throw new Error('Unexpected picomatch inclusion in runtime bundle');
}
