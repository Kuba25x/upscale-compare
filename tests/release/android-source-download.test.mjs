import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readSource } from '../../scripts/android-source-download.mjs';

const url = 'https://repo.maven.apache.org/maven2/dependency.pom';
const text = (response) => response.text();

function download(responses, readBody = text) {
  const delays = [];
  const calls = [];
  const result = readSource(url, readBody, {
    request: async (requestUrl, { signal }) => {
      assert.equal(requestUrl, url);
      assert.ok(signal instanceof AbortSignal);
      const response = responses[calls.length];
      calls.push(signal);
      if (response instanceof Error) throw response;
      assert.ok(response);
      return response;
    },
    sleep: async (ms) => delays.push(ms),
  });
  return { result, calls, delays };
}

test('recovers from a Maven rate limit and respects Retry-After', async () => {
  const { result, calls, delays } = download([
    new Response('rate limited', { status: 429, headers: { 'Retry-After': '3' } }),
    new Response('<project/>'),
  ]);
  assert.equal(await result, '<project/>');
  assert.equal(calls.length, 2);
  assert.deepEqual(delays, [3000]);
});

test('retries a transient connection failure and a timeout while reading the response body', async () => {
  const connection = new TypeError('fetch failed', {
    cause: Object.assign(new Error('connection reset'), { code: 'ECONNRESET' }),
  });
  const interrupted = new Response(
    new ReadableStream({
      start(controller) {
        controller.error(new DOMException('The operation timed out', 'TimeoutError'));
      },
    }),
  );
  const archive = new Uint8Array([0, 1, 255, 2]);
  const { result, calls, delays } = download(
    [connection, interrupted, new Response(archive)],
    (response) => response.bytes(),
  );
  assert.deepEqual(await result, archive);
  assert.equal(new Set(calls).size, 3);
  assert.deepEqual(delays, [1000, 2000]);
});

test('fails immediately on a missing source or certificate error', async () => {
  const notFound = download([new Response(null, { status: 404 })]);
  await assert.rejects(notFound.result, /HTTP 404/);
  assert.equal(notFound.calls.length, 1);
  assert.deepEqual(notFound.delays, []);

  const tlsError = new TypeError('fetch failed', {
    cause: Object.assign(new Error('certificate expired'), { code: 'CERT_HAS_EXPIRED' }),
  });
  const invalidCertificate = download([tlsError]);
  await assert.rejects(invalidCertificate.result, /CERT_HAS_EXPIRED/);
  assert.equal(invalidCertificate.calls.length, 1);
  assert.deepEqual(invalidCertificate.delays, []);
});

test('fails once the request or Retry-After budget is exhausted', async () => {
  const unavailable = download(
    Array.from({ length: 4 }, () => new Response(null, { status: 503 })),
  );
  await assert.rejects(unavailable.result, /HTTP 503/);
  assert.equal(unavailable.calls.length, 4);
  assert.deepEqual(unavailable.delays, [1000, 2000, 4000]);

  const tooLong = download([new Response(null, { status: 429, headers: { 'Retry-After': '31' } })]);
  await assert.rejects(tooLong.result, /Retry-After exceeds/);
  assert.equal(tooLong.calls.length, 1);
  assert.deepEqual(tooLong.delays, []);
});

test('falls back to the Google Maven Central mirror after Maven Central exhausts 429 retries', async () => {
  const { createSourceReader } = await import('../../scripts/android-source-download.mjs');
  const seenUrls = [];
  const delays = [];
  const read = createSourceReader({
    request: async (requestUrl) => {
      seenUrls.push(requestUrl);
      if (requestUrl.startsWith('https://repo.maven.apache.org/maven2/')) {
        return new Response('Your ip has exceeded rate limits.', { status: 429 });
      }
      return new Response(`<mirror>${requestUrl}</mirror>`);
    },
    sleep: async (ms) => delays.push(ms),
  });

  const first = await read(
    'https://repo.maven.apache.org/maven2/com/google/guava/listenablefuture/1.0/listenablefuture-1.0.pom',
    text,
  );
  assert.equal(
    first,
    '<mirror>https://maven-central.storage-download.googleapis.com/maven2/com/google/guava/listenablefuture/1.0/listenablefuture-1.0.pom</mirror>',
  );
  assert.deepEqual(delays, [1000, 2000, 4000]);
  assert.equal(seenUrls.length, 5);

  const second = await read(
    'https://repo.maven.apache.org/maven2/com/google/guava/listenablefuture/1.0/listenablefuture-1.0-sources.jar',
    text,
  );
  assert.equal(
    second,
    '<mirror>https://maven-central.storage-download.googleapis.com/maven2/com/google/guava/listenablefuture/1.0/listenablefuture-1.0-sources.jar</mirror>',
  );
  assert.equal(seenUrls.length, 6);
  assert.equal(
    seenUrls[5],
    'https://maven-central.storage-download.googleapis.com/maven2/com/google/guava/listenablefuture/1.0/listenablefuture-1.0-sources.jar',
  );
});

test('never falls back on 404, certificate errors, or non-Maven-Central hosts', async () => {
  const { createSourceReader } = await import('../../scripts/android-source-download.mjs');
  const seenUrls = [];
  const read = createSourceReader({
    request: async (requestUrl) => {
      seenUrls.push(requestUrl);
      if (requestUrl.includes('missing')) return new Response(null, { status: 404 });
      if (requestUrl.includes('cert')) {
        throw new TypeError('fetch failed', {
          cause: Object.assign(new Error('certificate expired'), { code: 'CERT_HAS_EXPIRED' }),
        });
      }
      return new Response(null, { status: 429 });
    },
    sleep: async () => {},
  });

  await assert.rejects(read('https://repo.maven.apache.org/maven2/missing.pom', text), /HTTP 404/);
  await assert.rejects(
    read('https://repo.maven.apache.org/maven2/cert.pom', text),
    /CERT_HAS_EXPIRED/,
  );
  await assert.rejects(
    read('https://dl.google.com/dl/android/maven2/androidx/core/core.pom', text),
    /HTTP 429/,
  );
  assert.equal(
    seenUrls.some((entry) => entry.includes('storage-download.googleapis.com')),
    false,
  );
});
