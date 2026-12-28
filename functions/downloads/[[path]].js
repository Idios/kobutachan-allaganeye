const REPO = 'Idios/kobutachan-allaganeye';
const ALLOWED_FILE_RE =
  /^(?:allaganeye-v(?<mainVer>\d+\.\d+\.\d+)-windows\.zip|allaganeye-obs-plugin-v(?<obsVer>\d+\.\d+\.\d+)-windows(?<obsExt>\.zip|-installer\.exe))(?<sha>\.sha256)?$/;
const ALLOWED_METHODS = new Set(['GET', 'HEAD']);
const PASSTHROUGH_HEADERS = [
  'Content-Length',
  'ETag',
  'Content-Range',
  'Accept-Ranges',
];
const SECURITY_HEADERS = {
  'X-Content-Type-Options': 'nosniff',
  'X-Frame-Options': 'DENY',
  'Referrer-Policy': 'strict-origin-when-cross-origin',
};

function textResponse(status, body, extraHeaders = {}, method = 'GET') {
  const headers = new Headers(SECURITY_HEADERS);
  headers.set('Content-Type', 'text/plain; charset=utf-8');
  for (const [name, value] of Object.entries(extraHeaders)) {
    headers.set(name, value);
  }
  return new Response(method === 'HEAD' ? null : body, { status, headers });
}

function extractAllowedFile(context) {
  const rawPath = context?.params?.path;
  if (!Array.isArray(rawPath) || rawPath.length !== 1) {
    return null;
  }
  const fileName = rawPath[0];
  if (typeof fileName !== 'string') {
    return null;
  }
  const match = ALLOWED_FILE_RE.exec(fileName);
  if (!match || !match.groups) {
    return null;
  }
  let pathname;
  try {
    pathname = new URL(context.request.url).pathname;
  } catch {
    return null;
  }
  if (pathname !== `/downloads/${fileName}`) {
    return null;
  }
  const isSha256 = Boolean(match.groups.sha);
  const isInstallerExe = !isSha256 && match.groups.obsExt === '-installer.exe';
  return {
    fileName,
    version: match.groups.mainVer ?? match.groups.obsVer,
    isSha256,
    isInstallerExe,
  };
}

function cancelBody(response) {
  response.body?.cancel?.().catch(() => {});
}

export async function onRequest(context) {
  const { request } = context;
  const method = request.method;

  if (!ALLOWED_METHODS.has(method)) {
    return textResponse(
      405,
      'Method Not Allowed',
      {
        Allow: 'GET, HEAD',
        'Cache-Control': 'no-store',
      },
      method,
    );
  }

  const target = extractAllowedFile(context);
  if (!target) {
    return textResponse(404, 'Not Found', { 'Cache-Control': 'no-store' }, method);
  }

  const upstreamUrl = `https://github.com/${REPO}/releases/download/v${target.version}/${target.fileName}`;
  const upstreamHeaders = new Headers();
  const range = request.headers.get('Range');
  if (range !== null) {
    upstreamHeaders.set('Range', range);
  }

  let upstream;
  try {
    upstream = await fetch(upstreamUrl, {
      method,
      headers: upstreamHeaders,
      redirect: 'follow',
    });
  } catch {
    return textResponse(502, 'Bad Gateway', { 'Cache-Control': 'no-store' }, method);
  }

  if (upstream.status === 404) {
    cancelBody(upstream);
    return textResponse(
      404,
      'Not Found',
      { 'Cache-Control': 'public, max-age=60' },
      method,
    );
  }

  if (upstream.status === 416) {
    cancelBody(upstream);
    const extra = { 'Cache-Control': 'no-store' };
    const contentRange = upstream.headers.get('Content-Range');
    if (contentRange !== null) {
      extra['Content-Range'] = contentRange;
    }
    return textResponse(416, 'Range Not Satisfiable', extra, method);
  }

  if (upstream.status !== 200 && upstream.status !== 206) {
    cancelBody(upstream);
    return textResponse(502, 'Bad Gateway', { 'Cache-Control': 'no-store' }, method);
  }

  const headers = new Headers(SECURITY_HEADERS);
  if (target.isSha256) {
    headers.set('Content-Type', 'text/plain; charset=utf-8');
    headers.set('Content-Disposition', `inline; filename="${target.fileName}"`);
  } else if (target.isInstallerExe) {
    headers.set('Content-Type', 'application/vnd.microsoft.portable-executable');
    headers.set('Content-Disposition', `attachment; filename="${target.fileName}"`);
  } else {
    headers.set('Content-Type', 'application/zip');
    headers.set('Content-Disposition', `attachment; filename="${target.fileName}"`);
  }
  headers.set('Cache-Control', 'public, max-age=3600');
  headers.set('Vary', 'Range');

  const contentEncoding = upstream.headers.get('Content-Encoding');
  const isIdentityEncoding =
    contentEncoding === null || contentEncoding.trim().toLowerCase() === 'identity';
  for (const name of PASSTHROUGH_HEADERS) {
    if (name === 'Content-Length' && !isIdentityEncoding) {
      continue;
    }
    const value = upstream.headers.get(name);
    if (value !== null) {
      headers.set(name, value);
    }
  }

  if (method === 'HEAD') {
    cancelBody(upstream);
    return new Response(null, { status: upstream.status, headers });
  }

  return new Response(upstream.body, { status: upstream.status, headers });
}
