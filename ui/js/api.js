// The one door to the daemon. The page carries a per-launch token in a <meta> tag.
const TOKEN = document.querySelector('meta[name="oxide-token"]')?.content || '';

export class ApiError extends Error {
  constructor(message, status) { super(message); this.status = status; }
}

export async function api(path, { method, body, raw: rawBody, signal } = {}) {
  const res = await fetch('/api' + path, {
    method: method || (body !== undefined || rawBody ? 'POST' : 'GET'),
    headers: { Authorization: 'Bearer ' + TOKEN, ...(rawBody ? {} : { 'Content-Type': 'application/json' }) },
    body: rawBody || (body !== undefined ? JSON.stringify(body) : undefined),
    signal,
  });
  if (res.status === 401) {
    // The daemon restarted with a new token: reload once to pick it up.
    const last = Number(sessionStorage.getItem('oxide.reauth') || 0);
    if (Date.now() - last > 10000) { sessionStorage.setItem('oxide.reauth', String(Date.now())); location.reload(); }
  }
  if (!res.ok) {
    const e = await res.json().catch(() => ({}));
    throw new ApiError(e.error || res.statusText || `Request failed (${res.status})`, res.status);
  }
  if (res.status === 204) return null;
  return (res.headers.get('content-type') || '').includes('json') ? res.json() : res.blob();
}

export function socket(path) {
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  return new WebSocket(`${proto}//${location.host}${path}?token=${encodeURIComponent(TOKEN)}`);
}
