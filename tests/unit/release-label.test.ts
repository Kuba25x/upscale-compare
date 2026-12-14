import { describe, expect, it } from 'vitest';
import { webCommitLabel } from '../../src/lib/release-label';

describe('webCommitLabel', () => {
  it('extracts only the commit identifier without the stale semver prefix', () => {
    expect(webCommitLabel('0.1.0+aaaaaaa1')).toBe('Commit aaaaaaa1');
    expect(webCommitLabel('1.2.3+4690db6a')).toBe('Commit 4690db6a');
  });

  it('falls back cleanly to null when no real commit SHA is present', () => {
    expect(webCommitLabel('0.1.0+source')).toBeNull();
    expect(webCommitLabel('0.1.0+')).toBeNull();
    expect(webCommitLabel('0.1.0+   ')).toBeNull();
    expect(webCommitLabel('0.1.0')).toBeNull();
    expect(webCommitLabel('')).toBeNull();
  });
});
