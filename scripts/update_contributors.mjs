#!/usr/bin/env node
// scripts/update_contributors.mjs
// Generates theme-aware SVG contributor cards (GitHub API + external contributors.json)
// and updates the CONTRIBUTORS block in README.md and readme_en.md.
// Zero external dependencies (Node.js 20+).

import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";

const ROOT = process.cwd();
const CONFIG_PATH = path.join(ROOT, "contributors.json");
const OUT_DIR = path.join(ROOT, "docs", "images", "contributors");
const README_JA = path.join(ROOT, "README.md");
const README_EN = path.join(ROOT, "readme_en.md");
const START_MARKER = "<!-- CONTRIBUTORS:START -->";
const END_MARKER = "<!-- CONTRIBUTORS:END -->";

const CARD_W = 380;
const CARD_H = 100;

const THEMES = {
  light: {
    bg: "#ffffff",
    border: "#d0d7de",
    primary: "#1f2328",
    muted: "#59636e",
    sub: "#424a53",
    badgeBgAlpha: "0.12",
    badgeBorderAlpha: "0.35",
    avatarBgAlpha: "0.14",
  },
  dark: {
    bg: "#161b22",
    border: "#30363d",
    primary: "#e6edf3",
    muted: "#8b949e",
    sub: "#b1bac4",
    badgeBgAlpha: "0.18",
    badgeBorderAlpha: "0.42",
    avatarBgAlpha: "0.20",
  },
};

function escapeXml(str) {
  return String(str ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&apos;");
}

function escapeAttr(str) {
  return escapeXml(str);
}

function sanitizeSlug(raw) {
  const s = String(raw ?? "")
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return s || "contributor";
}

function hexToRgba(hex, alpha) {
  const h = String(hex ?? "#64748b").replace("#", "");
  if (h.length !== 6) return `rgba(100,116,139,${alpha})`;
  const r = parseInt(h.slice(0, 2), 16);
  const g = parseInt(h.slice(2, 4), 16);
  const b = parseInt(h.slice(4, 6), 16);
  return `rgba(${r},${g},${b},${alpha})`;
}

function estimateTextWidth(text, fontSize) {
  let units = 0;
  for (const ch of String(text ?? "")) {
    const cp = ch.codePointAt(0) ?? 0;
    if (cp > 0xff && ch !== "·" && ch !== "—") {
      units += 1.05;
    } else if ("ilj.,:;'|! ".includes(ch)) {
      units += 0.34;
    } else if ("mwMW".includes(ch)) {
      units += 0.82;
    } else if (cp >= 65 && cp <= 90) {
      units += 0.66;
    } else {
      units += 0.56;
    }
  }
  return Math.ceil(units * fontSize);
}

function guessMime(filePath, headerType) {
  if (headerType && headerType.startsWith("image/")) {
    return headerType.split(";")[0].trim();
  }
  const ext = path.extname(filePath).toLowerCase();
  if (ext === ".png") return "image/png";
  if (ext === ".jpg" || ext === ".jpeg") return "image/jpeg";
  if (ext === ".webp") return "image/webp";
  if (ext === ".gif") return "image/gif";
  if (ext === ".svg") return "image/svg+xml";
  return "image/png";
}

async function fetchJsonWithFallback(repo) {
  const apiUrl = `https://api.github.com/repos/${repo}/contributors?per_page=100`;
  const headers = {
    Accept: "application/vnd.github+json",
    "User-Agent": "erisscript-contributor-cards",
  };
  if (process.env.GITHUB_TOKEN) {
    headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
  }
  try {
    const res = await fetch(apiUrl, { headers });
    if (res.ok) {
      return await res.json();
    }
    console.warn(`GitHub API HTTP ${res.status}, attempting gh CLI fallback...`);
  } catch (err) {
    console.warn(`GitHub API fetch failed (${err.message}), attempting gh CLI fallback...`);
  }
  try {
    const out = execFileSync("gh", ["api", `repos/${repo}/contributors?per_page=100`], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
    return JSON.parse(out);
  } catch (err) {
    console.warn(`gh CLI fallback failed (${err.message}); continuing with external contributors only.`);
    return [];
  }
}

async function loadAvatarDataUri(entry) {
  if (entry.localAvatar) {
    const abs = path.resolve(ROOT, entry.localAvatar);
    if (fs.existsSync(abs)) {
      const buf = fs.readFileSync(abs);
      const mime = guessMime(abs, "");
      return `data:${mime};base64,${buf.toString("base64")}`;
    }
    console.warn(`Local avatar not found: ${entry.localAvatar}`);
  }
  if (entry.avatarUrl) {
    try {
      let url = entry.avatarUrl;
      if (url.includes("avatars.githubusercontent.com") && !/[?&]s=/.test(url)) {
        const sep = url.includes("?") ? "&" : "?";
        url = `${url}${sep}s=128`;
      }
      const res = await fetch(url, {
        headers: { "User-Agent": "Mozilla/5.0 (erisscript-contributor-cards)" },
      });
      if (res.ok) {
        const mime = guessMime(url, res.headers.get("content-type"));
        const buf = Buffer.from(await res.arrayBuffer());
        return `data:${mime};base64,${buf.toString("base64")}`;
      }
      console.warn(`Avatar fetch HTTP ${res.status} for ${entry.id}; using monogram fallback.`);
    } catch (err) {
      console.warn(`Avatar fetch failed for ${entry.id} (${err.message}); using monogram fallback.`);
    }
  }
  return null;
}

function renderCardSvg(entry, lang, themeName) {
  const t = THEMES[themeName];
  const accent = entry.accent || "#64748b";
  const badgeText = entry.badge || "Contributor";
  const roleText = lang === "ja" ? entry.role_ja : entry.role_en;
  const clipAvatarId = `av-${entry.slug}-${lang}-${themeName}`;
  const clipNameId = `nm-${entry.slug}-${lang}-${themeName}`;
  const clipRoleId = `rl-${entry.slug}-${lang}-${themeName}`;

  const badgeFontSize = 10;
  const badgeW = Math.min(186, Math.max(66, estimateTextWidth(badgeText, badgeFontSize) + 18));
  const badgeX = CARD_W - 16 - badgeW;
  const badgeY = 18;
  const badgeH = 20;
  const nameMaxW = Math.max(80, badgeX - 84 - 8);

  const badgeBg = hexToRgba(accent, t.badgeBgAlpha);
  const badgeBorder = hexToRgba(accent, t.badgeBorderAlpha);
  const avatarBg = hexToRgba(accent, t.avatarBgAlpha);
  const ringStroke = hexToRgba(accent, themeName === "dark" ? "0.75" : "0.60");
  const initial = Array.from(entry.name || "?")[0].toUpperCase();
  const fontStack = "-apple-system,BlinkMacSystemFont,'Segoe UI','Noto Sans JP','Hiragino Kaku Gothic ProN',Helvetica,Arial,sans-serif";
  const monoStack = "ui-monospace,SFMono-Regular,'SF Mono',Menlo,Consolas,monospace";

  const avatarMarkup = entry.avatarDataUri
    ? `<image href="${entry.avatarDataUri}" x="18" y="24" width="52" height="52" preserveAspectRatio="xMidYMid slice" clip-path="url(#${clipAvatarId})" />`
    : `<circle cx="44" cy="50" r="26" fill="${avatarBg}" />
  <text x="44" y="58" text-anchor="middle" font-family="${fontStack}" font-size="22" font-weight="700" fill="${accent}">${escapeXml(initial)}</text>`;

  return `<svg xmlns="http://www.w3.org/2000/svg" width="${CARD_W}" height="${CARD_H}" viewBox="0 0 ${CARD_W} ${CARD_H}" role="img" aria-label="${escapeAttr(entry.name)} (${escapeAttr(entry.handle)})">
  <defs>
    <clipPath id="${clipAvatarId}">
      <circle cx="44" cy="50" r="26" />
    </clipPath>
    <clipPath id="${clipNameId}">
      <rect x="84" y="14" width="${nameMaxW}" height="28" />
    </clipPath>
    <clipPath id="${clipRoleId}">
      <rect x="84" y="60" width="280" height="24" />
    </clipPath>
  </defs>
  <rect x="0.5" y="0.5" width="${CARD_W - 1}" height="${CARD_H - 1}" rx="12" fill="${t.bg}" stroke="${t.border}" />
  ${avatarMarkup}
  <circle cx="44" cy="50" r="26" fill="none" stroke="${ringStroke}" stroke-width="1.5" />
  <text x="84" y="33" font-family="${fontStack}" font-size="15" font-weight="700" fill="${t.primary}" clip-path="url(#${clipNameId})">${escapeXml(entry.name)}</text>
  <rect x="${badgeX}" y="${badgeY}" width="${badgeW}" height="${badgeH}" rx="10" fill="${badgeBg}" stroke="${badgeBorder}" stroke-width="1" />
  <text x="${badgeX + badgeW / 2}" y="${badgeY + 13.5}" text-anchor="middle" font-family="${fontStack}" font-size="${badgeFontSize}" font-weight="600" fill="${accent}">${escapeXml(badgeText)}</text>
  <text x="84" y="54" font-family="${monoStack}" font-size="11.5" fill="${t.muted}">${escapeXml(entry.handle)}</text>
  <text x="84" y="76" font-family="${fontStack}" font-size="11.5" fill="${t.sub}" clip-path="url(#${clipRoleId})">${escapeXml(roleText)}</text>
</svg>
`;
}

function buildReadmeBlock(entries, lang) {
  const lines = [START_MARKER, "<p>"];
  for (const e of entries) {
    const alt = lang === "ja"
      ? `${e.name} (${e.handle}) — ${e.role_ja}`
      : `${e.name} (${e.handle}) — ${e.role_en}`;
    const darkPath = `docs/images/contributors/${e.slug}-${lang}-dark.svg`;
    const lightPath = `docs/images/contributors/${e.slug}-${lang}-light.svg`;
    lines.push(
      `  <a href="${escapeAttr(e.url)}"><picture><source media="(prefers-color-scheme: dark)" srcset="${darkPath}" /><img src="${lightPath}" width="${CARD_W}" alt="${escapeAttr(alt)}" /></picture></a>`
    );
  }
  lines.push("</p>", END_MARKER);
  return lines.join("\n");
}

function replaceMarkerSection(filePath, newBlock) {
  if (!fs.existsSync(filePath)) {
    throw new Error(`README not found: ${filePath}`);
  }
  const content = fs.readFileSync(filePath, "utf8");
  const startIdx = content.indexOf(START_MARKER);
  const endIdx = content.indexOf(END_MARKER);
  if (startIdx < 0 || endIdx < 0 || endIdx < startIdx) {
    throw new Error(`Markers ${START_MARKER} / ${END_MARKER} not found in ${filePath}`);
  }
  const updated =
    content.slice(0, startIdx) +
    newBlock +
    content.slice(endIdx + END_MARKER.length);
  if (updated !== content) {
    fs.writeFileSync(filePath, updated, "utf8");
  }
}

async function main() {
  const config = JSON.parse(fs.readFileSync(CONFIG_PATH, "utf8"));
  const repo = config.repository;
  const excludes = new Set((config.exclude_github_logins || []).map((s) => s.toLowerCase()));
  const overrides = config.github_overrides || {};

  const externalEntries = [];
  const usedSlugs = new Set();

  for (const ext of config.external || []) {
    let slug = sanitizeSlug(ext.id || ext.name);
    while (usedSlugs.has(slug)) slug = `${slug}-x`;
    usedSlugs.add(slug);
    const extAvatarIsRemote = typeof ext.avatar === "string" && /^https?:\/\//i.test(ext.avatar);
    externalEntries.push({
      id: ext.id || slug,
      slug,
      name: ext.name,
      handle: ext.handle,
      url: ext.url,
      platform: ext.platform || "External",
      badge: ext.badge || `Special Thanks · ${ext.platform || "External"}`,
      role_ja: ext.role_ja || "コントリビューター",
      role_en: ext.role_en || "Contributor",
      accent: ext.accent || "#86b300",
      localAvatar: extAvatarIsRemote ? null : (ext.avatar || null),
      avatarUrl: ext.avatar_url || (extAvatarIsRemote ? ext.avatar : null),
      avatarDataUri: null,
    });
  }

  const ghRaw = await fetchJsonWithFallback(repo);
  const ghEntries = [];
  for (const u of Array.isArray(ghRaw) ? ghRaw : []) {
    if (!u || !u.login) continue;
    if (u.type === "Bot") continue;
    if (excludes.has(u.login.toLowerCase())) continue;
    const ov = overrides[u.login] || {};
    let slug = sanitizeSlug(`gh-${u.login}`);
    while (usedSlugs.has(slug)) slug = `${slug}-x`;
    usedSlugs.add(slug);
    ghEntries.push({
      id: u.login,
      slug,
      name: ov.name || u.login,
      handle: `@${u.login}`,
      url: u.html_url || `https://github.com/${u.login}`,
      platform: "GitHub",
      badge: ov.badge || "GitHub",
      role_ja: ov.role_ja || "コントリビューター（GitHub）",
      role_en: ov.role_en || "Contributor (GitHub)",
      accent: ov.accent || "#0969da",
      localAvatar: ov.avatar || null,
      avatarUrl: u.avatar_url || null,
      avatarDataUri: null,
    });
  }

  const allEntries = [...externalEntries, ...ghEntries];
  for (const entry of allEntries) {
    entry.avatarDataUri = await loadAvatarDataUri(entry);
  }

  fs.mkdirSync(OUT_DIR, { recursive: true });
  const generatedFiles = new Set();

  for (const entry of allEntries) {
    for (const lang of ["ja", "en"]) {
      for (const theme of ["light", "dark"]) {
        const fileName = `${entry.slug}-${lang}-${theme}.svg`;
        const filePath = path.join(OUT_DIR, fileName);
        fs.writeFileSync(filePath, renderCardSvg(entry, lang, theme), "utf8");
        generatedFiles.add(fileName);
      }
    }
  }

  for (const existing of fs.readdirSync(OUT_DIR)) {
    if (existing.endsWith(".svg") && !generatedFiles.has(existing)) {
      fs.unlinkSync(path.join(OUT_DIR, existing));
    }
  }

  replaceMarkerSection(README_JA, buildReadmeBlock(allEntries, "ja"));
  replaceMarkerSection(README_EN, buildReadmeBlock(allEntries, "en"));

  console.log(`Updated ${allEntries.length} contributor(s) (${generatedFiles.size} SVG files).`);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
