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
    assert.equal(res.headers.get('vary'), 'Range');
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

  it('streams valid OBS plugin .zip GET request from GitHub Releases', async () => {
    const zipBytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04, 0x0a, 0x00]);
    const calls = [];

    globalThis.fetch = async (url, init) => {
      calls.push({ url, init });
      return new Response(zipBytes, {
        status: 200,
        headers: {
          'Content-Type': 'application/octet-stream',
          'Content-Length': String(zipBytes.byteLength),
          ETag: '"obs-zip-etag"',
        },
      });
    };

    const fileName = 'allaganeye-obs-plugin-v0.5.0-windows.zip';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'GET',
        params: { path: [fileName] },
      }),
    );

    assert.equal(calls.length, 1);
    assert.equal(
      calls[0].url,
      `https://github.com/Idios/kobutachan-allaganeye/releases/download/v0.5.0/${fileName}`,
    );
    assert.equal(res.status, 200);
    assert.equal(res.headers.get('content-type'), 'application/zip');
    assert.equal(
      res.headers.get('content-disposition'),
      `attachment; filename="${fileName}"`,
    );
    assert.equal(res.headers.get('cache-control'), 'public, max-age=3600');
    assertSecurityHeaders(res.headers);
    assert.deepEqual(new Uint8Array(await res.arrayBuffer()), zipBytes);
  });

  it('streams valid OBS plugin installer .exe GET and HEAD requests', async () => {
    const exeBytes = new Uint8Array([0x4d, 0x5a, 0x90, 0x00]);
    const calls = [];

    globalThis.fetch = async (url, init) => {
      calls.push({ url, init });
      return new Response(exeBytes, {
        status: 200,
        headers: {
          'Content-Type': 'application/octet-stream',
          'Content-Length': String(exeBytes.byteLength),
          ETag: '"obs-exe-etag"',
        },
      });
    };

    const fileName = 'allaganeye-obs-plugin-v0.5.0-windows-installer.exe';
    const getRes = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'GET',
        params: { path: [fileName] },
      }),
    );

    assert.equal(calls.length, 1);
    assert.equal(
      calls[0].url,
      `https://github.com/Idios/kobutachan-allaganeye/releases/download/v0.5.0/${fileName}`,
    );
    assert.equal(getRes.status, 200);
    assert.equal(
      getRes.headers.get('content-type'),
      'application/vnd.microsoft.portable-executable',
    );
    assert.equal(
      getRes.headers.get('content-disposition'),
      `attachment; filename="${fileName}"`,
    );
    assert.equal(getRes.headers.get('cache-control'), 'public, max-age=3600');
    assertSecurityHeaders(getRes.headers);
    assert.deepEqual(new Uint8Array(await getRes.arrayBuffer()), exeBytes);

    const headRes = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'HEAD',
        params: { path: [fileName] },
      }),
    );
    assert.equal(calls.length, 2);
    assert.equal(calls[1].init.method, 'HEAD');
    assert.equal(headRes.status, 200);
    assert.equal(headRes.body, null);
    assert.equal(
      headRes.headers.get('content-type'),
      'application/vnd.microsoft.portable-executable',
    );
    assert.equal(
      headRes.headers.get('content-disposition'),
      `attachment; filename="${fileName}"`,
    );
    assertSecurityHeaders(headRes.headers);
  });

  it('streams valid OBS plugin .sha256 GET requests as inline UTF-8 text', async () => {
    const calls = [];
    for (const fileName of [
      'allaganeye-obs-plugin-v0.5.0-windows-installer.exe.sha256',
      'allaganeye-obs-plugin-v0.5.0-windows.zip.sha256',
    ]) {
      const checksumText = `deadbeef  ${fileName.replace(/\.sha256$/, '')}\n`;
      globalThis.fetch = async (url, init) => {
        calls.push({ url, init });
        return new Response(checksumText, {
          status: 200,
          headers: {
            'Content-Type': 'application/octet-stream',
            'Content-Length': String(Buffer.byteLength(checksumText, 'utf8')),
          },
        });
      };

      const res = await onRequest(
        makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
          method: 'GET',
          params: { path: [fileName] },
        }),
      );
      assert.equal(res.status, 200, fileName);
      assert.equal(res.headers.get('content-type'), 'text/plain; charset=utf-8', fileName);
      assert.equal(
        res.headers.get('content-disposition'),
        `inline; filename="${fileName}"`,
        fileName,
      );
      assert.equal(res.headers.get('cache-control'), 'public, max-age=3600', fileName);
      assertSecurityHeaders(res.headers);
      assert.equal(await res.text(), checksumText, fileName);
    }

    assert.equal(calls.length, 2);
    assert.equal(
      calls[0].url,
      'https://github.com/Idios/kobutachan-allaganeye/releases/download/v0.5.0/allaganeye-obs-plugin-v0.5.0-windows-installer.exe.sha256',
    );
    assert.equal(
      calls[1].url,
      'https://github.com/Idios/kobutachan-allaganeye/releases/download/v0.5.0/allaganeye-obs-plugin-v0.5.0-windows.zip.sha256',
    );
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
    assert.equal(res.headers.get('vary'), 'Range');
    assertSecurityHeaders(res.headers);

    assert.deepEqual(new Uint8Array(await res.arrayBuffer()), slice);
  });

  it('maps upstream 416 to 416 with forwarded Content-Range and cancels body', async () => {
    let canceled = 0;
    const makeUpstream = () => {
      const body = new ReadableStream({
        cancel() { canceled += 1; },
      });
      return new Response(body, {
        status: 416,
        headers: { 'Content-Range': 'bytes */100' },
      });
    };
    globalThis.fetch = async () => makeUpstream();

    const fileName = 'allaganeye-v0.5.0-windows.zip';
    for (const method of ['GET', 'HEAD']) {
      const res = await onRequest(
        makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
          method,
          headers: { Range: 'bytes=9999-' },
          params: { path: [fileName] },
        }),
      );
      assert.equal(res.status, 416, method);
      assert.equal(res.headers.get('content-range'), 'bytes */100', method);
      assert.equal(res.headers.get('cache-control'), 'no-store', method);
      assertSecurityHeaders(res.headers);
      if (method === 'HEAD') assert.equal(res.body, null);
    }
    assert.equal(canceled, 2);
  });

  it('omits Content-Length when upstream uses non-identity Content-Encoding', async () => {
    globalThis.fetch = async () =>
      new Response('deadbeef\n', {
        status: 200,
        headers: {
          'Content-Encoding': 'gzip',
          'Content-Length': '999',
        },
      });
    const fileName = 'allaganeye-v0.5.0-windows.zip.sha256';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        params: { path: [fileName] },
      }),
    );
    assert.equal(res.status, 200);
    assert.equal(res.headers.get('content-length'), null);
    assert.equal(res.headers.get('vary'), 'Range');
    assertSecurityHeaders(res.headers);
  });

  it('strips query string from upstreamUrl and omits Range when absent', async () => {
    const calls = [];
    globalThis.fetch = async (url, init) => {
      calls.push({ url, init });
      return new Response(new Uint8Array([1, 2]), { status: 200 });
    };
    const fileName = 'allaganeye-v0.5.0-windows.zip';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}?cachebust=1`, {
        params: { path: [fileName] },
      }),
    );
    assert.equal(res.status, 200);
    assert.equal(
      calls[0].url,
      `https://github.com/Idios/kobutachan-allaganeye/releases/download/v0.5.0/${fileName}`,
    );
    assert.equal(new Headers(calls[0].init.headers).get('range'), null);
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
      {
        label: 'main app installer exe disallowed',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows-installer.exe',
        params: { path: ['allaganeye-v0.5.0-windows-installer.exe'] },
      },
      {
        label: 'obs plugin exe without installer suffix',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v0.5.0-windows.exe',
        params: { path: ['allaganeye-obs-plugin-v0.5.0-windows.exe'] },
      },
      {
        label: 'obs plugin installer zip disallowed',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v0.5.0-windows-installer.zip',
        params: { path: ['allaganeye-obs-plugin-v0.5.0-windows-installer.zip'] },
      },
      {
        label: 'obs plugin installer sig disallowed',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v0.5.0-windows-installer.exe.sig',
        params: { path: ['allaganeye-obs-plugin-v0.5.0-windows-installer.exe.sig'] },
      },
      {
        label: 'obs plugin linux zip disallowed',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v0.5.0-linux.zip',
        params: { path: ['allaganeye-obs-plugin-v0.5.0-linux.zip'] },
      },
      {
        label: 'main app installer sha256 disallowed',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows-installer.exe.sha256',
        params: { path: ['allaganeye-v0.5.0-windows-installer.exe.sha256'] },
      },
      {
        label: 'non-array string path param',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows.zip',
        params: { path: 'allaganeye-v0.5.0-windows.zip' },
      },
      {
        label: 'null path param',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows.zip',
        params: { path: null },
      },
      {
        label: 'numeric path param',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows.zip',
        params: { path: 123 },
      },
      {
        label: 'non-string array element number',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows.zip',
        params: { path: [123] },
      },
      {
        label: 'non-string array element null',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows.zip',
        params: { path: [null] },
      },
      {
        label: 'non-string array element object with toString',
        url: 'https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows.zip',
        params: { path: [{ toString: () => 'allaganeye-v0.5.0-windows.zip' }] },
      },
      {
        label: 'double-encoded filename',
        url: 'https://clip.allaganeye.cc/downloads/%2561llaganeye-v0.4.1-windows.zip',
        params: { path: ['%61llaganeye-v0.4.1-windows.zip'] },
      },
      {
        label: 'encoded dot-dot traversal',
        url: 'https://clip.allaganeye.cc/downloads/%2e%2e%2fallaganeye-v0.4.1-windows.zip',
        params: { path: ['%2e%2e%2fallaganeye-v0.4.1-windows.zip'] },
      },
    ];

    for (const tc of invalidCases) {
      const res = await onRequest(makeContext(tc.url, { params: tc.params }));
      assert.equal(res.status, 404, tc.label);
      assertSecurityHeaders(res.headers);
    }

    const invalidHead = await onRequest(
      makeContext('https://clip.allaganeye.cc/downloads/latest.zip', {
        method: 'HEAD',
        params: { path: ['latest.zip'] },
      }),
    );
    assert.equal(invalidHead.status, 404);
    assert.equal(invalidHead.body, null);
    assertSecurityHeaders(invalidHead.headers);

    assert.equal(fetchCount, 0);
  });

  it('returns 405 without calling fetch for disallowed HTTP methods', async () => {
    let fetchCount = 0;
    globalThis.fetch = async () => {
      fetchCount += 1;
      throw new Error('fetch must not be called');
    };

    const fileName = 'allaganeye-v0.4.1-windows.zip';
    for (const method of ['POST', 'DELETE', 'PUT', 'OPTIONS', 'PATCH']) {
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

  it('cancels upstream body on HEAD 200, upstream 404, and upstream 500/302', async () => {
    let canceled = 0;
    const makeResponse = (status) =>
      new Response(new ReadableStream({ cancel() { canceled += 1; } }), { status });

    const fileName = 'allaganeye-v0.5.0-windows.zip';
    globalThis.fetch = async () => makeResponse(200);
    const headOk = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'HEAD',
        params: { path: [fileName] },
      }),
    );
    assert.equal(headOk.status, 200);
    assert.equal(headOk.body, null);

    globalThis.fetch = async () => makeResponse(404);
    const head404 = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'HEAD',
        params: { path: [fileName] },
      }),
    );
    assert.equal(head404.status, 404);
    assert.equal(head404.body, null);

    globalThis.fetch = async () => makeResponse(500);
    const head500 = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'HEAD',
        params: { path: [fileName] },
      }),
    );
    assert.equal(head500.status, 502);
    assert.equal(head500.body, null);

    globalThis.fetch = async () => makeResponse(302);
    const get302 = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        params: { path: [fileName] },
      }),
    );
    assert.equal(get302.status, 502);
    assert.equal(get302.headers.get('cache-control'), 'no-store');
    assert.equal(canceled, 4);
  });

  it('maps HEAD fetch rejection to 502 with null body and no-store', async () => {
    globalThis.fetch = async () => {
      throw new TypeError('network error');
    };
    const fileName = 'allaganeye-v0.5.0-windows.zip';
    const res = await onRequest(
      makeContext(`https://clip.allaganeye.cc/downloads/${fileName}`, {
        method: 'HEAD',
        params: { path: [fileName] },
      }),
    );
    assert.equal(res.status, 502);
    assert.equal(res.body, null);
    assert.equal(res.headers.get('cache-control'), 'no-store');
    assertSecurityHeaders(res.headers);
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
