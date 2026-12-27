import assert from 'node:assert/strict';
import { afterEach, describe, it } from 'node:test';
import * as mod from '../functions/downloads/[[path]].js';

const { onRequest } = mod;

const ORIGINAL_FETCH = globalThis.fetch;
const EXPECTED_SECURITY_HEADERS = {
  'x-content-type-options': 'nosniff',
  'x-frame-options': 'DENY',
  'referrer-policy': 'strict-origin-when-cross-origin',
};

function assertSecurityHeaders(headers) {
  for (const [name, expected] of Object.entries(EXPECTED_SECURITY_HEADERS)) {
    assert.equal(headers.get(name), expected, `expected ${name} to be ${expected}`);
  }
}

function makeContext(url, { method = 'GET', headers = {}, params } = {}) {
  const request = new Request(url, { method, headers });
  return {
    request,
    params: params === undefined ? {} : params,
  };
}

afterEach(() => {
  globalThis.fetch = ORIGINAL_FETCH;
});

describe('functions/downloads/[[path]].js', () => {
  it('exports only onRequest', () => {
    assert.deepEqual(Object.keys(mod), ['onRequest']);
    assert.equal(typeof onRequest, 'function');
  });

  it('streams valid .zip GET request from GitHub Releases with required headers', async () => {
    const zipBytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04, 0x14, 0x00]);
    const calls = [];

    globalThis.fetch = async (url, init) => {
      calls.push({ url, init });
      return new Response(zipBytes, {
        status: 200,
        headers: {
          'Content-Type': 'application/octet-stream',
          'Content-Length': String(zipBytes.byteLength),
          ETag: '"abc123"',
          'Accept-Ranges': 'bytes',
        },
      });
    };

    const fileName = 'allaganeye-v0.4.1-windows.zip';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'GET',
        params: { path: [fileName] },
      }),
    );

    assert.equal(calls.length, 1);
    assert.equal(
      calls[0].url,
      `https://github.com/Idios/kobutachan-allaganeye/releases/download/v0.4.1/${fileName}`,
    );
    assert.equal(calls[0].init.method, 'GET');
    assert.equal(calls[0].init.redirect, 'follow');

    assert.equal(res.status, 200);
    assert.equal(res.headers.get('content-type'), 'application/zip');
    assert.equal(
      res.headers.get('content-disposition'),
      `attachment; filename="${fileName}"`,
    );
    assert.equal(res.headers.get('cache-control'), 'public, max-age=3600');
    assert.equal(res.headers.get('content-length'), String(zipBytes.byteLength));
    assert.equal(res.headers.get('etag'), '"abc123"');
    assert.equal(res.headers.get('accept-ranges'), 'bytes');
    assert.equal(res.headers.get('content-range'), null);
    assertSecurityHeaders(res.headers);

    const body = new Uint8Array(await res.arrayBuffer());
    assert.deepEqual(body, zipBytes);
  });

  it('streams valid .zip.sha256 GET request as inline UTF-8 text', async () => {
    const checksumText = 'deadbeef  allaganeye-v0.4.1-windows.zip\n';
    const calls = [];

    globalThis.fetch = async (url, init) => {
      calls.push({ url, init });
      return new Response(checksumText, {
        status: 200,
        headers: {
          'Content-Type': 'application/octet-stream',
          'Content-Length': String(Buffer.byteLength(checksumText, 'utf8')),
          ETag: '"sha256-etag"',
        },
      });
    };

    const fileName = 'allaganeye-v0.4.1-windows.zip.sha256';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'GET',
        params: { path: [fileName] },
      }),
    );

    assert.equal(calls.length, 1);
    assert.equal(
      calls[0].url,
      `https://github.com/Idios/kobutachan-allaganeye/releases/download/v0.4.1/${fileName}`,
    );
    assert.equal(calls[0].init.method, 'GET');
    assert.equal(calls[0].init.redirect, 'follow');

    assert.equal(res.status, 200);
    assert.equal(res.headers.get('content-type'), 'text/plain; charset=utf-8');
    assert.equal(
      res.headers.get('content-disposition'),
      `inline; filename="${fileName}"`,
    );
    assert.equal(res.headers.get('cache-control'), 'public, max-age=3600');
    assert.equal(res.headers.get('etag'), '"sha256-etag"');
    assertSecurityHeaders(res.headers);

    assert.equal(await res.text(), checksumText);
  });

  it('handles HEAD request with null body and forwarded headers', async () => {
    const calls = [];

    globalThis.fetch = async (url, init) => {
      calls.push({ url, init });
      return new Response('should-not-be-returned', {
        status: 200,
        headers: {
          'Content-Length': '176743857',
          ETag: '"head-etag"',
          'Accept-Ranges': 'bytes',
        },
      });
    };

    const fileName = 'allaganeye-v0.4.1-windows.zip';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'HEAD',
        params: { path: [fileName] },
      }),
    );

    assert.equal(calls.length, 1);
    assert.equal(calls[0].init.method, 'HEAD');
    assert.equal(calls[0].init.redirect, 'follow');

    assert.equal(res.status, 200);
    assert.equal(res.body, null);
    assert.equal(res.headers.get('content-type'), 'application/zip');
    assert.equal(
      res.headers.get('content-disposition'),
      `attachment; filename="${fileName}"`,
    );
    assert.equal(res.headers.get('cache-control'), 'public, max-age=3600');
    assert.equal(res.headers.get('content-length'), '176743857');
    assert.equal(res.headers.get('etag'), '"head-etag"');
    assert.equal(res.headers.get('accept-ranges'), 'bytes');
    assertSecurityHeaders(res.headers);
  });

  it('forwards Range header and returns 206 partial content', async () => {
    const slice = new Uint8Array([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    const calls = [];

    globalThis.fetch = async (url, init) => {
      calls.push({ url, init });
      return new Response(slice, {
        status: 206,
        headers: {
          'Content-Range': 'bytes 0-15/100',
          'Accept-Ranges': 'bytes',
          'Content-Length': '16',
        },
      });
    };

    const fileName = 'allaganeye-v0.4.1-windows.zip';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'GET',
        headers: { Range: 'bytes=0-15' },
        params: { path: [fileName] },
      }),
    );

    assert.equal(calls.length, 1);
    assert.equal(new Headers(calls[0].init.headers).get('range'), 'bytes=0-15');
    assert.equal(res.status, 206);
    assert.equal(res.headers.get('content-range'), 'bytes 0-15/100');
    assert.equal(res.headers.get('accept-ranges'), 'bytes');
    assert.equal(res.headers.get('content-length'), '16');
    assert.equal(res.headers.get('cache-control'), 'public, max-age=3600');
    assertSecurityHeaders(res.headers);

    assert.deepEqual(new Uint8Array(await res.arrayBuffer()), slice);
  });

  it('returns 404 without calling fetch for invalid paths or filenames', async () => {
    let fetchCount = 0;
    globalThis.fetch = async () => {
      fetchCount += 1;
      throw new Error('fetch must not be called');
    };

    const invalidCases = [
      {
        label: 'empty array',
        url: 'https://clip.allaganeye.cc/downloads/',
        params: { path: [] },
      },
      {
        label: 'missing path param',
        url: 'https://clip.allaganeye.cc/downloads/',
        params: {},
      },
      {
        label: 'empty segment',
        url: 'https://clip.allaganeye.cc/downloads/',
        params: { path: [''] },
      },
      {
        label: 'multiple segments',
        url: 'https://clip.allaganeye.cc/downloads/v0.4.1/allaganeye-v0.4.1-windows.zip',
        params: { path: ['v0.4.1', 'allaganeye-v0.4.1-windows.zip'] },
      },
      {
        label: 'traversal segment',
        url: 'https://clip.allaganeye.cc/downloads/../allaganeye-v0.4.1-windows.zip',
        params: { path: ['..', 'allaganeye-v0.4.1-windows.zip'] },
      },
      {
        label: 'traversal in single segment',
        url: 'https://clip.allaganeye.cc/downloads/../allaganeye-v0.4.1-windows.zip',
        params: { path: ['../allaganeye-v0.4.1-windows.zip'] },
      },
      {
        label: 'encoded traversal in single segment',
        url: 'https://clip.allaganeye.cc/downloads/..%2fallaganeye-v0.4.1-windows.zip',
        params: { path: ['..%2fallaganeye-v0.4.1-windows.zip'] },
      },
      {
        label: 'trailing slash',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.4.1-windows.zip/',
        params: { path: ['allaganeye-v0.4.1-windows.zip'] },
      },
      {
        label: 'percent-encoded valid filename',
        url: 'https://clip.allaganeye.cc/downloads/%61llaganeye-v0.4.1-windows.zip',
        params: { path: ['allaganeye-v0.4.1-windows.zip'] },
      },
      {
        label: 'linux zip',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.4.1-linux.zip',
        params: { path: ['allaganeye-v0.4.1-linux.zip'] },
      },
      {
        label: 'two-part version',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.4-windows.zip',
        params: { path: ['allaganeye-v0.4-windows.zip'] },
      },
      {
        label: 'prerelease version',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.4.1-rc1-windows.zip',
        params: { path: ['allaganeye-v0.4.1-rc1-windows.zip'] },
      },
      {
        label: 'unsupported suffix',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.4.1-windows.zip.sig',
        params: { path: ['allaganeye-v0.4.1-windows.zip.sig'] },
      },
      {
        label: 'latest alias',
        url: 'https://clip.allaganeye.cc/downloads/latest.zip',
        params: { path: ['latest.zip'] },
      },
    ];

    for (const tc of invalidCases) {
      const res = await onRequest(makeContext(tc.url, { params: tc.params }));
      assert.equal(res.status, 404, tc.label);
      assertSecurityHeaders(res.headers);
    }

    assert.equal(fetchCount, 0);
  });

  it('returns 405 without calling fetch for disallowed HTTP methods', async () => {
    let fetchCount = 0;
    globalThis.fetch = async () => {
      fetchCount += 1;
      throw new Error('fetch must not be called');
    };

    const fileName = 'allaganeye-v0.4.1-windows.zip';
    for (const method of ['POST', 'DELETE', 'PUT']) {
      const res = await onRequest(
        makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
          method,
          params: { path: [fileName] },
        }),
      );
      assert.equal(res.status, 405, method);
      assert.equal(res.headers.get('allow'), 'GET, HEAD', method);
      assertSecurityHeaders(res.headers);
    }

    assert.equal(fetchCount, 0);
  });

  it('maps upstream 404 to 404 with max-age=60', async () => {
    globalThis.fetch = async () => new Response('Not Found', { status: 404 });

    const fileName = 'allaganeye-v9.9.9-windows.zip';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        params: { path: [fileName] },
      }),
    );

    assert.equal(res.status, 404);
    assert.equal(res.headers.get('cache-control'), 'public, max-age=60');
    assertSecurityHeaders(res.headers);
  });

  it('maps unexpected upstream statuses (500, 503, 403) to 502 with no-store', async () => {
    const fileName = 'allaganeye-v0.4.1-windows.zip';

    for (const status of [500, 503, 403]) {
      globalThis.fetch = async () => new Response('error', { status });
      const res = await onRequest(
        makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
          params: { path: [fileName] },
        }),
      );
      assert.equal(res.status, 502, `upstream ${status}`);
      assert.equal(res.headers.get('cache-control'), 'no-store', `upstream ${status}`);
      assertSecurityHeaders(res.headers);
    }
  });

  it('maps fetch rejection to 502 with no-store', async () => {
    globalThis.fetch = async () => {
      throw new TypeError('network error');
    };

    const fileName = 'allaganeye-v0.4.1-windows.zip';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        params: { path: [fileName] },
      }),
    );

    assert.equal(res.status, 502);
    assert.equal(res.headers.get('cache-control'), 'no-store');
    assertSecurityHeaders(res.headers);
  });
});
