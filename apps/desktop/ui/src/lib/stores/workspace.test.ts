import { describe, expect, it } from 'vitest';
import { computeBudgetBreakdown, estimateTokens, formatTokens } from './workspace.svelte';
import type { FileEntry } from '../ipc';

function makeFile(rel_path: string, size: number, selected: boolean, outline_selected = false): FileEntry {
  return {
    abs_path: `/proj/${rel_path}`,
    rel_path,
    filename: rel_path.split('/').pop() ?? rel_path,
    extension: '.ts',
    size,
    selected,
    outline_selected,
    is_large: false,
    outline_supported: true,
  };
}

describe('workspace token budget calculations', () => {
  it('computes ceil(bytes / 3.8) matching Rust models.rs', () => {
    expect(estimateTokens(0)).toBe(0);
    expect(estimateTokens(3800)).toBe(1000);
    expect(formatTokens(12500)).toBe('~12.5k tok');
  });

  it('flags exceedsWarn at >= 85% budget and separates full vs outline tokens', () => {
    const files = [
      makeFile('src/big.ts', 380_000, true, false),
      makeFile('src/ref.ts', 38_000, false, true),
    ];
    const stats = computeBudgetBreakdown(files, 100_000);
    expect(stats.fullCount).toBe(1);
    expect(stats.outlineCount).toBe(1);
    expect(stats.fullTokens).toBe(100_000);
    expect(stats.outlineTokens).toBeGreaterThan(0);
    expect(stats.exceedsWarn).toBe(true);
  });
});
