const TAG_RE = /^v[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z]+)*$/;
const EXE_NAME_RE = /^EXBuddy-v[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z]+)*-windows-x64\.exe$/;
const MAX_CACHEABLE_BYTES = 250 * 1024 * 1024;
const LATEST_CACHE_TTL_SECS = 120;
const NO_RELEASE_CACHE_TTL_SECS = 60;
const LATEST_R2_KEY = "meta/latest.json";

function jsonResponse(payload, status = 200, extraHeaders = {}) {
  return new Response(JSON.stringify(payload), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...extraHeaders,
    },
  });
}

function logEvent(level, data) {
  const line = JSON.stringify(data);
  if (level === "error") {
    console.error(line);
  } else {
    console.log(line);
  }
}

function isAllowedAsset(filename) {
  return filename === "SHA256SUMS.txt" || EXE_NAME_RE.test(filename);
}

function assetContentType(filename) {
  if (filename === "SHA256SUMS.txt") {
    return "text/plain; charset=utf-8";
  }
  return "application/vnd.microsoft.portable-executable";
}

function normalizeRepo(env) {
  const owner = env.GITHUB_OWNER || "EX-CT";
  const repo = env.GITHUB_REPO || "EXBuddy";
  return { owner, repo, slug: `${owner}/${repo}` };
}

function noReleaseResponse(repoSlug, cacheHeader) {
  const body = {
    ok: true,
    has_release: false,
    repo: repoSlug,
    source: "cloudflare-mirror",
    latest: null,
  };
  return jsonResponse(body, 200, {
    "Cache-Control": `public, max-age=${NO_RELEASE_CACHE_TTL_SECS}`,
    "X-EXBuddy-Cache": cacheHeader,
  });
}

async function resolveLatestTagFromRedirect(repo) {
  const latestPageUrl = `https://github.com/${repo.owner}/${repo.repo}/releases/latest`;
  const resp = await fetch(latestPageUrl, {
    method: "GET",
    redirect: "manual",
    headers: {
      "User-Agent": "EXBuddy-Update-Mirror/1.0",
      Accept: "text/html",
    },
  });

  if (resp.status === 404) {
    return { tag: null, missing: true };
  }

  if (resp.status >= 300 && resp.status < 400) {
    const loc = resp.headers.get("Location") || "";
    const match = loc.match(/\/releases\/tag\/([^/?#]+)$/);
    if (!match) {
      return { tag: null, missing: true };
    }
    return { tag: decodeURIComponent(match[1]), missing: false };
  }

  if (resp.status === 200) {
    return { tag: null, missing: true };
  }

  throw new Error(`latest_redirect_status_${resp.status}`);
}

async function probeAssetSize(url) {
  const resp = await fetch(url, {
    method: "HEAD",
    redirect: "follow",
    headers: { "User-Agent": "EXBuddy-Update-Mirror/1.0" },
  });
  if (!resp.ok) {
    return null;
  }
  const clRaw = resp.headers.get("Content-Length");
  const cl = clRaw ? Number.parseInt(clRaw, 10) : Number.NaN;
  return Number.isFinite(cl) && cl > 0 ? cl : 0;
}

async function tryEnrichFromGitHubApi(env, repo, tag) {
  const ghHeaders = {
    "User-Agent": "EXBuddy-Update-Mirror/1.0",
    Accept: "application/vnd.github+json",
    "X-GitHub-Api-Version": "2022-11-28",
  };
  if (env.GITHUB_TOKEN) {
    ghHeaders.Authorization = `Bearer ${env.GITHUB_TOKEN}`;
  }
  try {
    const apiUrl = `https://api.github.com/repos/${repo.owner}/${repo.repo}/releases/tags/${encodeURIComponent(tag)}`;
    const resp = await fetch(apiUrl, { headers: ghHeaders });
    if (!resp.ok) {
      logEvent("info", { event: "github_api_enrich_skipped", tag, status: resp.status });
      return null;
    }
    const raw = await resp.json();
    const rawNotes = typeof raw.body === "string" ? raw.body : "";
    const notes = rawNotes.length > 8000 ? `${rawNotes.slice(0, 8000)}\n...` : rawNotes;
    return {
      name: typeof raw.name === "string" && raw.name ? raw.name : `EXBuddy ${tag}`,
      published_at: typeof raw.published_at === "string" ? raw.published_at : "",
      notes,
      html_url:
        typeof raw.html_url === "string" && raw.html_url
          ? raw.html_url
          : `https://github.com/${repo.slug}/releases/tag/${encodeURIComponent(tag)}`,
    };
  } catch (err) {
    logEvent("info", {
      event: "github_api_enrich_error",
      tag,
      error: err instanceof Error ? err.message : String(err),
    });
    return null;
  }
}

async function handleLatest(request, env, ctx, url) {
  const repo = normalizeRepo(env);
  const cache = caches.default;
  const cacheKey = new Request(`${url.origin}/latest.json`, { method: "GET" });

  const cached = await cache.match(cacheKey);
  if (cached) {
    const hitHeaders = new Headers(cached.headers);
    hitHeaders.set("X-EXBuddy-Cache", "HIT-EDGE");
    return new Response(cached.body, {
      status: cached.status,
      headers: hitHeaders,
    });
  }

  let resolved;
  try {
    resolved = await resolveLatestTagFromRedirect(repo);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    logEvent("error", { event: "github_latest_redirect_error", repo: repo.slug, error: message });
    return fallbackLatestFromR2(env, repo.slug, message);
  }

  if (resolved.missing || !resolved.tag) {
    const resp = noReleaseResponse(repo.slug, "MISS-NONE");
    ctx.waitUntil(cache.put(cacheKey, resp.clone()));
    return resp;
  }

  const tag = resolved.tag;
  if (!TAG_RE.test(tag)) {
    logEvent("error", { event: "invalid_release_tag", repo: repo.slug, tag });
    return jsonResponse({ ok: false, error: "invalid_release_tag" }, 502);
  }

  const exeName = `EXBuddy-${tag}-windows-x64.exe`;
  const sumsName = "SHA256SUMS.txt";
  const exeR2Key = `releases/${tag}/${exeName}`;
  const exeUpstreamUrl = `https://github.com/${repo.owner}/${repo.repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(exeName)}`;
  const sumsUpstreamUrl = `https://github.com/${repo.owner}/${repo.repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(sumsName)}`;

  let exeSize = null;
  let sumsOk = false;

  const r2ExeHead = await env.RELEASES_BUCKET.head(exeR2Key);
  const r2SumsHead = await env.RELEASES_BUCKET.head(`releases/${tag}/${sumsName}`);
  if (r2ExeHead && r2SumsHead) {
    exeSize = r2ExeHead.size;
    sumsOk = true;
  } else {
    const [probedExe, probedSums] = await Promise.all([
      r2ExeHead ? Promise.resolve(r2ExeHead.size) : probeAssetSize(exeUpstreamUrl),
      r2SumsHead ? Promise.resolve(r2SumsHead.size) : probeAssetSize(sumsUpstreamUrl),
    ]);
    exeSize = probedExe;
    sumsOk = probedSums !== null;
  }

  if (exeSize === null || !sumsOk) {
    logEvent("error", {
      event: "release_missing_assets",
      repo: repo.slug,
      tag,
      hasExe: exeSize !== null,
      hasSums: sumsOk,
    });
    const resp = noReleaseResponse(repo.slug, "MISS-INCOMPLETE");
    ctx.waitUntil(cache.put(cacheKey, resp.clone()));
    return resp;
  }

  const enriched = await tryEnrichFromGitHubApi(env, repo, tag);
  const normalized = {
    ok: true,
    has_release: true,
    repo: repo.slug,
    tag,
    version: tag.replace(/^v/, ""),
    name: enriched?.name ?? `EXBuddy ${tag}`,
    published_at: enriched?.published_at ?? "",
    notes: enriched?.notes ?? "",
    html_url:
      enriched?.html_url ??
      `https://github.com/${repo.slug}/releases/tag/${encodeURIComponent(tag)}`,
    exe_name: exeName,
    exe_size: exeSize,
    exe_url: `${url.origin}/download/${encodeURIComponent(tag)}/${encodeURIComponent(exeName)}`,
    sha256sums_url: `${url.origin}/download/${encodeURIComponent(tag)}/${encodeURIComponent(sumsName)}`,
    source: "cloudflare-mirror",
  };

  const payloadText = JSON.stringify(normalized);
  const resp = new Response(payloadText, {
    status: 200,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": `public, max-age=${LATEST_CACHE_TTL_SECS}`,
      "X-EXBuddy-Cache": enriched ? "MISS-REDIRECT-API" : "MISS-REDIRECT",
    },
  });

  ctx.waitUntil(cache.put(cacheKey, resp.clone()));
  ctx.waitUntil(
    env.RELEASES_BUCKET.put(LATEST_R2_KEY, payloadText, {
      httpMetadata: { contentType: "application/json; charset=utf-8" },
      customMetadata: { tag, repo: repo.slug },
    }).catch((err) => {
      logEvent("error", {
        event: "r2_put_latest_failed",
        error: err instanceof Error ? err.message : String(err),
      });
    }),
  );

  logEvent("info", { event: "latest_refreshed", repo: repo.slug, tag, enriched: Boolean(enriched) });
  return resp;
}

async function fallbackLatestFromR2(env, repoSlug, reason) {
  try {
    const obj = await env.RELEASES_BUCKET.get(LATEST_R2_KEY);
    if (obj) {
      return new Response(obj.body, {
        status: 200,
        headers: {
          "Content-Type": "application/json; charset=utf-8",
          "Cache-Control": "public, max-age=30",
          "X-EXBuddy-Cache": "STALE-R2",
        },
      });
    }
  } catch (err) {
    logEvent("error", {
      event: "r2_get_latest_failed",
      repo: repoSlug,
      error: err instanceof Error ? err.message : String(err),
    });
  }
  return jsonResponse({ ok: false, error: reason }, 502);
}

function buildRangeResponseHeaders(obj, contentType, filename, hasRange) {
  const headers = new Headers();
  obj.writeHttpMetadata(headers);
  headers.set("Content-Type", contentType);
  headers.set("Accept-Ranges", "bytes");
  headers.set("Cache-Control", "public, max-age=31536000, immutable");
  headers.set("X-EXBuddy-Cache", "HIT-R2");
  if (obj.httpEtag) {
    headers.set("ETag", obj.httpEtag);
  }
  if (filename.endsWith(".exe")) {
    headers.set("Content-Disposition", `attachment; filename="${filename}"`);
  }

  if (hasRange && obj.range) {
    const offset = obj.range.offset ?? 0;
    const length = obj.range.length ?? Math.max(0, obj.size - offset);
    const end = Math.max(offset, offset + length - 1);
    headers.set("Content-Range", `bytes ${offset}-${end}/${obj.size}`);
    headers.set("Content-Length", String(length));
    return { status: 206, headers };
  }

  headers.set("Content-Length", String(obj.size));
  return { status: 200, headers };
}

async function fillR2FromUpstream(env, upstreamUrl, r2Key, contentType, customMetadata) {
  try {
    if (await env.RELEASES_BUCKET.head(r2Key)) {
      return;
    }
    const bgResp = await fetch(upstreamUrl, {
      method: "GET",
      redirect: "follow",
      headers: { "User-Agent": "EXBuddy-Update-Mirror/1.0" },
    });
    if (!bgResp.ok || !bgResp.body) {
      logEvent("error", {
        event: "download_r2_bg_fetch_failed",
        key: r2Key,
        status: bgResp.status,
      });
      return;
    }
    const clRaw = bgResp.headers.get("Content-Length");
    const cl = clRaw ? Number.parseInt(clRaw, 10) : Number.NaN;
    if (!Number.isFinite(cl) || cl <= 0 || cl > MAX_CACHEABLE_BYTES) {
      logEvent("error", { event: "download_r2_bg_invalid_len", key: r2Key, contentLength: clRaw });
      return;
    }

    const fixed = new FixedLengthStream(cl);
    await Promise.all([
      bgResp.body.pipeTo(fixed.writable),
      env.RELEASES_BUCKET.put(r2Key, fixed.readable, {
        httpMetadata: { contentType },
        customMetadata,
      }),
    ]);
    logEvent("info", { event: "download_r2_filled", key: r2Key, size: cl });
  } catch (err) {
    logEvent("error", {
      event: "download_r2_fill_failed",
      key: r2Key,
      error: err instanceof Error ? err.message : String(err),
    });
  }
}

async function handleDownload(request, env, ctx, tag, filename) {
  if (!TAG_RE.test(tag) || !isAllowedAsset(filename)) {
    return jsonResponse({ ok: false, error: "forbidden_asset" }, 403);
  }

  const repo = normalizeRepo(env);
  const r2Key = `releases/${tag}/${filename}`;
  const contentType = assetContentType(filename);

  if (request.method === "HEAD") {
    const head = await env.RELEASES_BUCKET.head(r2Key);
    if (head) {
      const headers = new Headers();
      head.writeHttpMetadata(headers);
      headers.set("Content-Type", contentType);
      headers.set("Content-Length", String(head.size));
      headers.set("Accept-Ranges", "bytes");
      headers.set("Cache-Control", "public, max-age=31536000, immutable");
      headers.set("X-EXBuddy-Cache", "HIT-R2");
      if (head.httpEtag) {
        headers.set("ETag", head.httpEtag);
      }
      if (filename.endsWith(".exe")) {
        headers.set("Content-Disposition", `attachment; filename="${filename}"`);
      }
      return new Response(null, { status: 200, headers });
    }
  } else {
    const hasRange = request.headers.has("Range");
    const obj = await env.RELEASES_BUCKET.get(
      r2Key,
      hasRange ? { range: request.headers } : undefined,
    );
    if (obj) {
      const { status, headers } = buildRangeResponseHeaders(obj, contentType, filename, hasRange);
      logEvent("info", { event: "download_r2_hit", key: r2Key, status });
      return new Response(obj.body, { status, headers });
    }
  }

  const upstreamUrl = `https://github.com/${repo.owner}/${repo.repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(filename)}`;
  const upstream = await fetch(upstreamUrl, {
    method: request.method,
    redirect: "follow",
    headers: { "User-Agent": "EXBuddy-Update-Mirror/1.0" },
  });

  if (!upstream.ok) {
    logEvent("error", {
      event: "download_upstream_failed",
      key: r2Key,
      status: upstream.status,
    });
    return jsonResponse(
      { ok: false, error: upstream.status === 404 ? "asset_not_found" : "upstream_error" },
      upstream.status === 404 ? 404 : 502,
    );
  }

  const outHeaders = new Headers();
  outHeaders.set("Content-Type", contentType);
  outHeaders.set("Cache-Control", "public, max-age=31536000, immutable");
  if (filename.endsWith(".exe")) {
    outHeaders.set("Content-Disposition", `attachment; filename="${filename}"`);
  }
  const clRaw = upstream.headers.get("Content-Length");
  const cl = clRaw ? Number.parseInt(clRaw, 10) : Number.NaN;
  if (Number.isFinite(cl) && cl > 0) {
    outHeaders.set("Content-Length", String(cl));
  }

  if (request.method === "HEAD") {
    outHeaders.set("X-EXBuddy-Cache", "MISS-HEAD");
    return new Response(null, { status: 200, headers: outHeaders });
  }

  if (upstream.body && Number.isFinite(cl) && cl > 0 && cl <= MAX_CACHEABLE_BYTES) {
    ctx.waitUntil(
      fillR2FromUpstream(env, upstreamUrl, r2Key, contentType, {
        tag,
        filename,
        repo: repo.slug,
      }),
    );
    outHeaders.set("X-EXBuddy-Cache", "MISS-FILLING-R2");
    return new Response(upstream.body, { status: 200, headers: outHeaders });
  }

  outHeaders.set("X-EXBuddy-Cache", "MISS-STREAM");
  return new Response(upstream.body, { status: 200, headers: outHeaders });
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    try {
      if (request.method !== "GET" && request.method !== "HEAD") {
        return jsonResponse({ ok: false, error: "method_not_allowed" }, 405);
      }

      if (url.pathname === "/health") {
        const repo = normalizeRepo(env);
        return jsonResponse({
          ok: true,
          service: "exbuddy-update-mirror",
          repo: repo.slug,
          host: url.hostname,
        });
      }

      if (url.pathname === "/latest.json" && request.method === "GET") {
        return await handleLatest(request, env, ctx, url);
      }

      const prefix = "/download/";
      if (url.pathname.startsWith(prefix)) {
        const rest = url.pathname.slice(prefix.length);
        const parts = rest.split("/");
        if (parts.length !== 2) {
          return jsonResponse({ ok: false, error: "invalid_download_path" }, 400);
        }
        const tag = decodeURIComponent(parts[0]);
        const filename = decodeURIComponent(parts[1]);
        return await handleDownload(request, env, ctx, tag, filename);
      }

      return jsonResponse({ ok: false, error: "not_found" }, 404);
    } catch (err) {
      logEvent("error", {
        event: "unhandled_error",
        path: url.pathname,
        error: err instanceof Error ? err.message : String(err),
      });
      return jsonResponse({ ok: false, error: "internal_error" }, 500);
    }
  },
};
