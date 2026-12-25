import { afterEach, expect, it, vi } from 'vitest';
import { emptyMetadata } from '../../shared/model';
const native = vi.hoisted(() => ({
  pick: vi.fn(),
  paths: vi.fn(),
  discard: vi.fn(),
  save: vi.fn(),
  restore: vi.fn(),
  show: vi.fn(),
  hide: vi.fn(),
}));
vi.mock('@capacitor/core', () => ({
  Capacitor: { convertFileSrc: (path: string) => `local:${path}` },
  registerPlugin: () => native,
}));
afterEach(() => {
  vi.resetModules();
  vi.resetAllMocks();
});
const original = {
  id: '00000000-0000-4000-8000-000000000001',
  name: '8K.png',
  type: 'image/png',
  width: 7680,
  height: 4320,
  size: 64 * 1024 * 1024,
  sha256: 'a'.repeat(64),
};
it('accepts Android originals larger than the unchanged web limit without loading bytes into JS', async () => {
  native.pick.mockResolvedValue({ images: [original] });
  native.paths.mockResolvedValue({ paths: { [original.id]: '/private/original' } });
  const { pickOriginals } = await import('../../src/lib/android');
  const [image] = await pickOriginals(1);
  expect(image.url).toBe('local:/private/original');
  expect(image.file).toBeUndefined();
  const { MAX_FILE_BYTES } = await import('../../shared/model');
  expect(MAX_FILE_BYTES).toBe(20 * 1024 * 1024);
});
it('discards a rejected native batch including unknown-length oversized input', async () => {
  native.pick.mockResolvedValue({ images: [{ ...original, size: 256 * 1024 * 1024 + 1 }] });
  native.discard.mockResolvedValue({});
  const { pickOriginals } = await import('../../src/lib/android');
  await expect(pickOriginals(1)).rejects.toThrow();
  expect(native.discard).toHaveBeenCalledWith({ ids: [original.id] });
  expect(native.paths).not.toHaveBeenCalled();
});
it('does not replace a corrupt saved session with an empty one', async () => {
  native.restore.mockResolvedValue({ session: { images: [] }, paths: {} });
  const { restoreAndroidSession } = await import('../../src/lib/android');
  await expect(restoreAndroidSession()).rejects.toThrow();
  expect(native.save).not.toHaveBeenCalled();
});
it('strips transient URLs from the persisted session and preserves cleanup warnings', async () => {
  native.save.mockResolvedValue({ warning: 'Cleanup will be retried.' });
  const { saveAndroidSession } = await import('../../src/lib/android');
  const result = await saveAndroidSession({
    images: [1, 2].map((n) => ({
      ...original,
      id: `00000000-0000-4000-8000-00000000000${n}`,
      label: `Image ${n}`,
      url: 'file:///private/transient',
      metadata: { technology: '', input: '', preset: '', renderingResolution: '' },
    })),
    metadata: emptyMetadata(),
    config: {
      mode: 'split',
      selected: [0, 1],
      divider: 0.5,
      view: { zoom: null, center: { x: 0, y: 0 } },
    },
  });
  expect(result.warning).toContain('Cleanup');
  expect(native.save).toHaveBeenCalledOnce();
  const saved = native.save.mock.calls[0][0].session.images[0];
  expect(saved.url).toBeUndefined();
  expect(saved.file).toBeUndefined();
  expect(saved.sha256).toBe(original.sha256);
  expect(saved.size).toBe(original.size);
});

it('persists single-image and ten-image sessions and rejects invalid selections or over-limit batches', async () => {
  const { saveAndroidSession } = await import('../../src/lib/android');
  const makeImage = (n: number) => ({
    ...original,
    id: `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`,
    label: `Image ${n}`,
    url: 'file:///private/transient',
    metadata: { technology: '', input: '', preset: '', renderingResolution: '' },
  });
  const baseConfig = {
    mode: 'split' as const,
    selected: [0, 0] as [number, number],
    divider: 0.5,
    view: { zoom: null, center: { x: 0, y: 0 } },
  };
  const one = makeImage(1);
  await saveAndroidSession({ images: [one], metadata: emptyMetadata(), config: baseConfig });
  expect(native.save).toHaveBeenCalledOnce();
  await expect(
    saveAndroidSession({
      images: [one],
      metadata: emptyMetadata(),
      config: { ...baseConfig, selected: [0, 1] },
    }),
  ).rejects.toThrow();

  const ten = Array.from({ length: 10 }, (_, index) => makeImage(index + 1));
  await saveAndroidSession({
    images: ten,
    metadata: emptyMetadata(),
    config: { ...baseConfig, selected: [0, 9] },
  });
  expect(native.save).toHaveBeenCalledTimes(2);
  await expect(
    saveAndroidSession({
      images: [...ten, makeImage(11)],
      metadata: emptyMetadata(),
      config: { ...baseConfig, selected: [0, 9] },
    }),
  ).rejects.toThrow();
  expect(native.save).toHaveBeenCalledTimes(2);
});

it('delegates Android insets and light system icons to the native DisplayLayout integration', async () => {
  const { default: config } = await import('../../capacitor.config');
  expect(config.plugins?.SystemBars).toMatchObject({
    hidden: false,
    insetsHandling: 'disable',
    style: 'DARK',
  });
});

it('sends Photo Picker bounds and explicit Files selection without changing source bytes', async () => {
  native.pick.mockResolvedValue({ images: [original] });
  native.paths.mockResolvedValue({ paths: { [original.id]: '/private/original' } });
  const { pickOriginals } = await import('../../src/lib/android');
  await pickOriginals(10, 1);
  expect(native.pick).toHaveBeenLastCalledWith({ limit: 10, minimum: 1, source: 'photos' });
  await pickOriginals(1, 1, 'files');
  expect(native.pick).toHaveBeenLastCalledWith({ limit: 1, minimum: 1, source: 'files' });
});
it('cancels before constructing local URLs or changing native storage', async () => {
  native.pick.mockResolvedValue({ images: [] });
  const { pickOriginals } = await import('../../src/lib/android');
  expect(await pickOriginals(10, 1)).toEqual([]);
  expect(native.paths).not.toHaveBeenCalled();
  expect(native.save).not.toHaveBeenCalled();
  expect(native.discard).not.toHaveBeenCalled();
});
it('rejects out-of-range returned images and unsupported formats without saving a session', async () => {
  const { pickOriginals } = await import('../../src/lib/android');
  native.pick.mockResolvedValue({
    images: Array.from({ length: 11 }, (_, index) => ({
      ...original,
      id: `00000000-0000-4000-8000-${String(index + 1).padStart(12, '0')}`,
    })),
  });
  await expect(pickOriginals(10, 1)).rejects.toThrow('up to 10');
  expect(native.discard).toHaveBeenCalledOnce();
  native.pick.mockResolvedValue({ images: [{ ...original, type: 'image/gif' }] });
  await expect(pickOriginals(1, 1)).rejects.toThrow();
  expect(native.paths).not.toHaveBeenCalled();
  expect(native.save).not.toHaveBeenCalled();
});

it('extracts read-only embedded Upscale Compare metadata when picking PNG/JPEG/WebP originals', async () => {
  const utf8 = new TextEncoder();
  const basePng = Uint8Array.from(
    Buffer.from(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
      'base64',
    ),
  );
  const payload = utf8.encode(
    JSON.stringify({
      format: 'upscale-compare-image-metadata',
      version: 1,
      label: 'DLSS 4 Balanced',
      technology: 'DLSS (Preset K)',
      input: 'DLSS',
      preset: 'Balanced',
      rendering_resolution: '2227x1253',
      game: 'Cyberpunk 2077',
      gpu: 'RTX 5080',
    }),
  );
  const keyword = utf8.encode('UpscaleCompare');
  const chunkData = new Uint8Array(keyword.length + 5 + payload.length);
  chunkData.set(keyword, 0);
  chunkData.set(payload, keyword.length + 5);
  const chunk = new Uint8Array(12 + chunkData.length);
  new DataView(chunk.buffer).setUint32(0, chunkData.length, false);
  chunk.set(utf8.encode('iTXt'), 4);
  chunk.set(chunkData, 8);
  const iendStart = basePng.length - 12;
  const pngWithMeta = new Uint8Array(basePng.length + chunk.length);
  pngWithMeta.set(basePng.subarray(0, iendStart), 0);
  pngWithMeta.set(chunk, iendStart);
  pngWithMeta.set(basePng.subarray(iendStart), iendStart + chunk.length);

  const originalFetch = globalThis.fetch;
  globalThis.fetch = vi.fn().mockResolvedValue({
    ok: true,
    arrayBuffer: async () => pngWithMeta.buffer,
  }) as unknown as typeof fetch;

  try {
    native.pick.mockResolvedValue({ images: [original] });
    native.paths.mockResolvedValue({ paths: { [original.id]: '/private/original.png' } });
    const { pickOriginals } = await import('../../src/lib/android');
    const { getEmbeddedSessionMetadata } = await import('../../src/lib/embedded-metadata');
    const [picked] = await pickOriginals(10, 1);
    expect(picked.label).toBe('DLSS 4 Balanced');
    expect(picked.metadata).toEqual({
      technology: 'DLSS (Preset K)',
      input: 'DLSS',
      preset: 'Balanced',
      renderingResolution: '2227x1253',
    });
    expect(getEmbeddedSessionMetadata([picked])).toEqual([
      { game: 'Cyberpunk 2077', gpu: 'RTX 5080' },
    ]);
  } finally {
    globalThis.fetch = originalFetch;
  }
});
