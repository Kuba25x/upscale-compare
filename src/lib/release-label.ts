/**
 * Extracts the commit identifier from a `<semver>+<commit>` release string for WWW/PWA UI.
 * Returns `null` when no commit SHA is available so stale package versions are never shown.
 */
export function webCommitLabel(release: string): string | null {
  const plus = release.indexOf('+');
  if (plus === -1) return null;
  const commit = release.slice(plus + 1).trim();
  if (!commit || commit === 'source') return null;
  return `Commit ${commit}`;
}
