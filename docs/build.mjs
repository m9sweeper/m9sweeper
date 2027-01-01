#!/usr/bin/env node
/**
 * Zero-dependency Markdown-to-HTML documentation compiler for m9sweeper v2.
 *
 * Uses ONLY Node.js built-ins (node:fs, node:path, node:zlib) — zero frameworks,
 * zero npm dependencies, zero node_modules, ~50ms build time.
 *
 * Modes:
 *   node docs/build.mjs          -> Builds compact pre-compressed embedded docs in docs/dist/
 *                                   (embedded directly into m9-dash at /docs/ via build.rs).
 *   node docs/build.mjs --site   -> Builds standalone GitHub Pages site in docs/site/
 *                                   (includes logo, demo GIF, screenshots, .nojekyll).
 *   node docs/build.mjs --check  -> Validates all docs/content/*.md frontmatter & Markdown.
 */

import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';

const DOCS_DIR = import.meta.dirname;
const REPO_ROOT = path.resolve(DOCS_DIR, '..');
const CONTENT_DIR = path.join(DOCS_DIR, 'content');
const args = new Set(process.argv.slice(2));
const CHECK_ONLY = args.has('--check');
const SITE_MODE = args.has('--site');
const OUT_DIR = path.join(DOCS_DIR, SITE_MODE ? 'site' : 'dist');

function escapeHtml(str) {
	return String(str)
		.replace(/&/g, '&amp;')
		.replace(/</g, '&lt;')
		.replace(/>/g, '&gt;')
		.replace(/"/g, '&quot;')
		.replace(/'/g, '&#39;');
}

function sanitizeHref(raw) {
	const trimmed = String(raw ?? '').trim();
	if (/^(https?:\/\/|\.\/|\.\.\/|\/|#)/i.test(trimmed)) {
		return escapeHtml(trimmed);
	}
	return '#';
}

function slugify(text) {
	return String(text)
		.toLowerCase()
		.replace(/[^a-z0-9]+/g, '-')
		.replace(/^-+|-+$/g, '');
}

/**
 * Parses minimal YAML frontmatter delimited by `---` lines.
 */
function parseFrontmatter(raw, fileName) {
	const normalized = raw.replace(/\r\n/g, '\n');
	if (!normalized.startsWith('---\n')) {
		throw new Error(`${fileName}: missing opening '---' YAML frontmatter`);
	}
	const endIdx = normalized.indexOf('\n---\n', 4);
	if (endIdx === -1) {
		throw new Error(`${fileName}: missing closing '---' YAML frontmatter`);
	}
	const fmBlock = normalized.slice(4, endIdx);
	const body = normalized.slice(endIdx + 5).trim();
	const meta = {};

	for (const line of fmBlock.split('\n')) {
		const trimmed = line.trim();
		if (!trimmed || trimmed.startsWith('#')) continue;
		const colon = trimmed.indexOf(':');
		if (colon === -1) continue;
		const key = trimmed.slice(0, colon).trim();
		let val = trimmed.slice(colon + 1).trim();
		if (
			(val.startsWith('"') && val.endsWith('"')) ||
			(val.startsWith("'") && val.endsWith("'"))
		) {
			try {
				val = val.startsWith('"') ? JSON.parse(val) : val.slice(1, -1);
			} catch {
				val = val.slice(1, -1);
			}
		} else if (/^\d+$/.test(val)) {
			val = Number(val);
		}
		meta[key] = val;
	}

	for (const req of ['id', 'order', 'category', 'title', 'summary']) {
		if (meta[req] === undefined || meta[req] === '') {
			throw new Error(`${fileName}: missing required frontmatter field '${req}'`);
		}
	}
	if (!/^[a-z0-9-]+$/.test(String(meta.id))) {
		throw new Error(`${fileName}: invalid guide id '${meta.id}' (expected lowercase slug)`);
	}
	if (!body) {
		throw new Error(`${fileName}: empty Markdown body`);
	}

	return {
		id: String(meta.id),
		order: Number(meta.order),
		category: String(meta.category),
		title: String(meta.title),
		summary: String(meta.summary),
		body,
		sourceFile: fileName
	};
}

/**
 * Formats inline Markdown tokens (`code`, **bold**, *italic*, [links](url), ![img](url))
 * onto already HTML-escaped text.
 */
function renderInline(raw) {
	const codeSpans = [];
	let out = raw.replace(/`([^`\n]+)`/g, (_, code) => {
		const token = `\u0000CODE${codeSpans.length}\u0000`;
		codeSpans.push(`<code>${escapeHtml(code)}</code>`);
		return token;
	});

	out = escapeHtml(out);
	out = out.replace(/!\[([^\]]*)\]\(([^)]+)\)/g, (_, alt, src) => {
		return `<img src="${sanitizeHref(src)}" alt="${alt}" loading="lazy" class="doc-img" />`;
	});
	out = out.replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_, label, href) => {
		const safe = sanitizeHref(href);
		const ext = /^https?:\/\//i.test(href) ? ' target="_blank" rel="noopener noreferrer"' : '';
		return `<a href="${safe}"${ext}>${label}</a>`;
	});
	out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
	out = out.replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<em>$2</em>');

	return out.replace(/\u0000CODE(\d+)\u0000/g, (_, idx) => codeSpans[Number(idx)] ?? '');
}

/**
 * Compiles standard Markdown to clean, semantic, XSS-safe HTML.
 */
function renderMarkdown(markdown) {
	const lines = markdown.replace(/\r\n/g, '\n').split('\n');
	const html = [];
	let i = 0;

	while (i < lines.length) {
		const line = lines[i];

		// Blank line
		if (!line.trim()) {
			i++;
			continue;
		}

		// Fenced code block
		const fenceMatch = line.match(/^```([a-zA-Z0-9_-]*)\s*$/);
		if (fenceMatch) {
			const lang = fenceMatch[1] || 'text';
			const codeLines = [];
			i++;
			while (i < lines.length && !/^```\s*$/.test(lines[i])) {
				codeLines.push(lines[i]);
				i++;
			}
			i++; // skip closing fence
			const codeText = codeLines.join('\n');
			html.push(
				`<div class="code-wrap"><div class="code-bar"><span class="code-lang">${escapeHtml(lang)}</span><button type="button" class="copy-btn" data-copy>Copy</button></div><pre><code class="lang-${escapeHtml(lang)}">${escapeHtml(codeText)}</code></pre></div>`
			);
			continue;
		}

		// Headings (# .. ####)
		const headingMatch = line.match(/^(#{1,4})\s+(.+)$/);
		if (headingMatch) {
			const level = headingMatch[1].length;
			const titleText = headingMatch[2].trim();
			const anchor = slugify(titleText);
			html.push(`<h${level} id="${anchor}">${renderInline(titleText)}</h${level}>`);
			i++;
			continue;
		}

		// Horizontal rule
		if (/^(\s*[-*_]\s*){3,}$/.test(line)) {
			html.push('<hr />');
			i++;
			continue;
		}

		// Blockquote / GitHub Callout
		if (line.startsWith('>')) {
			const quoteLines = [];
			while (i < lines.length && lines[i].startsWith('>')) {
				quoteLines.push(lines[i].replace(/^>\s?/, ''));
				i++;
			}
			const first = quoteLines[0] ?? '';
			const alertMatch = first.match(/^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]$/i);
			if (alertMatch) {
				const kind = alertMatch[1].toLowerCase();
				const bodyHtml = quoteLines
					.slice(1)
					.map((l) => renderInline(l))
					.join('<br />');
				html.push(
					`<div class="callout callout-${kind}"><strong>${escapeHtml(alertMatch[1].toUpperCase())}</strong><p>${bodyHtml}</p></div>`
				);
			} else {
				html.push(`<blockquote><p>${quoteLines.map((l) => renderInline(l)).join('<br />')}</p></blockquote>`);
			}
			continue;
		}

		// Pipe table
		if (
			line.includes('|') &&
			i + 1 < lines.length &&
			/^\s*\|?[\s:-]+\|[\s|:-]*$/.test(lines[i + 1])
		) {
			const parseRow = (r) =>
				r
					.trim()
					.replace(/^\|/, '')
					.replace(/\|$/, '')
					.split('|')
					.map((c) => c.trim());
			const headers = parseRow(line);
			i += 2;
			const rows = [];
			while (i < lines.length && lines[i].includes('|') && lines[i].trim() !== '') {
				rows.push(parseRow(lines[i]));
				i++;
			}
			const thead = `<thead><tr>${headers.map((h) => `<th>${renderInline(h)}</th>`).join('')}</tr></thead>`;
			const tbody = `<tbody>${rows
				.map((r) => `<tr>${headers.map((_, ci) => `<td>${renderInline(r[ci] ?? '')}</td>`).join('')}</tr>`)
				.join('')}</tbody>`;
			html.push(`<div class="table-wrap"><table>${thead}${tbody}</table></div>`);
			continue;
		}

		// Unordered list (- / * / •)
		if (/^\s*([-*•])\s+/.test(line)) {
			const items = [];
			while (i < lines.length && /^\s*([-*•])\s+/.test(lines[i])) {
				items.push(lines[i].replace(/^\s*[-*•]\s+/, ''));
				i++;
			}
			html.push(`<ul>${items.map((it) => `<li>${renderInline(it)}</li>`).join('')}</ul>`);
			continue;
		}

		// Ordered list (1. )
		if (/^\s*\d+\.\s+/.test(line)) {
			const items = [];
			while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
				items.push(lines[i].replace(/^\s*\d+\.\s+/, ''));
				i++;
			}
			html.push(`<ol>${items.map((it) => `<li>${renderInline(it)}</li>`).join('')}</ol>`);
			continue;
		}

		// Paragraph (accumulate until blank line or block starter)
		const paraLines = [];
		while (
			i < lines.length &&
			lines[i].trim() !== '' &&
			!/^(```|#{1,4}\s|>|\s*[-*•]\s+|\s*\d+\.\s+|(\s*[-*_]\s*){3,}$)/.test(lines[i])
		) {
			paraLines.push(lines[i]);
			i++;
		}
		html.push(`<p>${paraLines.map((l) => renderInline(l)).join('<br />')}</p>`);
	}

	return html.join('\n');
}

function loadGuides() {
	if (!fs.existsSync(CONTENT_DIR)) {
		throw new Error(`Missing docs content directory: ${CONTENT_DIR}`);
	}
	const files = fs
		.readdirSync(CONTENT_DIR)
		.filter((f) => f.endsWith('.md'))
		.sort();
	if (files.length === 0) {
		throw new Error(`No Markdown files found in ${CONTENT_DIR}`);
	}

	const guides = [];
	const seenIds = new Set();
	for (const file of files) {
		const raw = fs.readFileSync(path.join(CONTENT_DIR, file), 'utf8');
		const guide = parseFrontmatter(raw, file);
		if (seenIds.has(guide.id)) {
			throw new Error(`Duplicate guide id '${guide.id}' in ${file}`);
		}
		seenIds.add(guide.id);
		guide.html = renderMarkdown(guide.body);
		guides.push(guide);
	}
	guides.sort((a, b) => a.order - b.order || a.id.localeCompare(b.id));
	return guides;
}

const STYLES_CSS = `:root {
  --bg: #f8fafc;
  --surface: #ffffff;
  --surface-2: #f1f5f9;
  --border: #e2e8f0;
  --text: #0f172a;
  --muted: #475569;
  --accent: #2563eb;
  --accent-soft: #dbeafe;
  --code-bg: #0f172a;
  --code-fg: #e2e8f0;
  --shadow: 0 1px 3px rgba(15, 23, 42, 0.08);
}
[data-theme="dark"] {
  --bg: #0b1120;
  --surface: #111827;
  --surface-2: #1e293b;
  --border: #1f2937;
  --text: #f1f5f9;
  --muted: #94a3b8;
  --accent: #60a5fa;
  --accent-soft: rgba(96, 165, 250, 0.16);
  --code-bg: #020617;
  --code-fg: #e2e8f0;
  --shadow: 0 1px 4px rgba(0, 0, 0, 0.35);
}
* { box-sizing: border-box; }
html, body { margin: 0; padding: 0; background: var(--bg); color: var(--text); font-family: system-ui, -apple-system, Segoe UI, Roboto, Ubuntu, sans-serif; line-height: 1.65; }
a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; }
.topbar { position: sticky; top: 0; z-index: 30; display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 0.75rem; padding: 0.7rem 1.25rem; background: var(--surface); border-bottom: 1px solid var(--border); box-shadow: var(--shadow); }
.brand { display: flex; align-items: center; gap: 0.6rem; font-weight: 700; font-size: 1.05rem; color: var(--text); }
.brand img { height: 28px; width: auto; }
.badge { display: inline-block; font-size: 0.72rem; font-weight: 600; padding: 0.15rem 0.5rem; border-radius: 999px; background: var(--accent-soft); color: var(--accent); border: 1px solid transparent; }
.badge-outline { background: transparent; color: var(--muted); border-color: var(--border); }
.controls { display: flex; align-items: center; gap: 0.5rem; flex-wrap: wrap; }
.search-input { width: 15rem; max-width: 60vw; padding: 0.4rem 0.7rem; border-radius: 0.45rem; border: 1px solid var(--border); background: var(--bg); color: var(--text); font-size: 0.88rem; }
.search-input:focus { outline: 2px solid var(--accent); outline-offset: 1px; }
.btn { display: inline-flex; align-items: center; gap: 0.3rem; padding: 0.38rem 0.72rem; border-radius: 0.45rem; border: 1px solid var(--border); background: var(--surface); color: var(--text); font-size: 0.84rem; font-weight: 600; cursor: pointer; text-decoration: none; }
.btn:hover { background: var(--surface-2); text-decoration: none; }
.btn-primary { background: var(--accent); color: #ffffff; border-color: var(--accent); }
.btn-primary:hover { opacity: 0.92; background: var(--accent); }
.layout { max-width: 82rem; margin: 0 auto; display: grid; grid-template-columns: 18rem minmax(0, 1fr); gap: 1.5rem; padding: 1.5rem 1.25rem 3rem; }
.sidebar { position: sticky; top: 4.5rem; align-self: start; max-height: calc(100vh - 5.5rem); overflow-y: auto; background: var(--surface); border: 1px solid var(--border); border-radius: 0.75rem; padding: 0.75rem; box-shadow: var(--shadow); }
.nav-group-label { font-size: 0.7rem; font-weight: 700; text-transform: uppercase; letter-spacing: 0.06em; color: var(--muted); padding: 0.65rem 0.55rem 0.25rem; }
.nav-group-label:first-child { padding-top: 0.2rem; }
.nav-list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 0.15rem; }
.nav-link { display: block; padding: 0.42rem 0.6rem; border-radius: 0.45rem; color: var(--text); font-size: 0.87rem; line-height: 1.35; }
.nav-link:hover { background: var(--surface-2); text-decoration: none; }
.nav-link.active { background: var(--accent-soft); color: var(--accent); font-weight: 600; }
.nav-empty { padding: 0.75rem; font-size: 0.84rem; color: var(--muted); display: none; }
.content { background: var(--surface); border: 1px solid var(--border); border-radius: 0.75rem; padding: 1.75rem 2rem; box-shadow: var(--shadow); min-width: 0; }
.content h1 { margin: 0.4rem 0 0.5rem; font-size: 1.9rem; line-height: 1.25; }
.content h2 { margin-top: 1.6rem; font-size: 1.3rem; border-bottom: 1px solid var(--border); padding-bottom: 0.3rem; }
.content h3 { margin-top: 1.25rem; font-size: 1.05rem; }
.lead { font-size: 1.02rem; color: var(--muted); margin: 0 0 1.25rem; }
.divider { height: 1px; background: var(--border); margin: 1.1rem 0 1.4rem; }
.content ul, .content ol { padding-left: 1.4rem; }
.content li { margin: 0.3rem 0; }
.content code { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 0.86em; background: var(--surface-2); padding: 0.12rem 0.35rem; border-radius: 0.3rem; }
.code-wrap { margin: 1rem 0; border-radius: 0.55rem; overflow: hidden; border: 1px solid var(--border); background: var(--code-bg); }
.code-bar { display: flex; align-items: center; justify-content: space-between; padding: 0.3rem 0.75rem; background: rgba(255, 255, 255, 0.05); border-bottom: 1px solid rgba(255, 255, 255, 0.08); }
.code-lang { font-size: 0.72rem; text-transform: uppercase; letter-spacing: 0.05em; color: #94a3b8; font-family: ui-monospace, monospace; }
.copy-btn { background: transparent; border: 1px solid rgba(148, 163, 184, 0.35); color: #cbd5e1; border-radius: 0.3rem; font-size: 0.72rem; padding: 0.12rem 0.45rem; cursor: pointer; }
.copy-btn:hover { background: rgba(255, 255, 255, 0.1); }
.code-wrap pre { margin: 0; padding: 0.9rem 1rem; overflow-x: auto; color: var(--code-fg); font-size: 0.85rem; line-height: 1.5; }
.code-wrap pre code { background: transparent; padding: 0; color: inherit; }
.callout { margin: 1rem 0; padding: 0.85rem 1rem; border-radius: 0.55rem; border-left: 4px solid var(--accent); background: var(--surface-2); }
.callout strong { display: block; font-size: 0.78rem; letter-spacing: 0.05em; margin-bottom: 0.25rem; }
.callout p { margin: 0; }
.callout-warning, .callout-caution { border-left-color: #f59e0b; }
.table-wrap { overflow-x: auto; margin: 1rem 0; }
table { width: 100%; border-collapse: collapse; font-size: 0.9rem; }
th, td { text-align: left; padding: 0.55rem 0.75rem; border-bottom: 1px solid var(--border); }
th { background: var(--surface-2); font-weight: 600; }
.hero-media { margin: 1.25rem 0; text-align: center; }
.hero-media img, .doc-img { max-width: 100%; border-radius: 0.65rem; border: 1px solid var(--border); box-shadow: var(--shadow); }
.gallery { display: grid; grid-template-columns: repeat(auto-fill, minmax(240px, 1fr)); gap: 0.9rem; margin-top: 1.25rem; }
.gallery figure { margin: 0; background: var(--surface-2); border: 1px solid var(--border); border-radius: 0.55rem; padding: 0.5rem; }
.gallery figcaption { font-size: 0.78rem; color: var(--muted); margin-top: 0.35rem; text-align: center; }
.pager { display: flex; justify-content: space-between; gap: 1rem; margin-top: 2rem; padding-top: 1.2rem; border-top: 1px solid var(--border); }
.pager a { display: flex; flex-direction: column; padding: 0.6rem 0.9rem; border: 1px solid var(--border); border-radius: 0.5rem; min-width: 10rem; }
.pager a:hover { background: var(--surface-2); text-decoration: none; }
.pager small { color: var(--muted); font-size: 0.74rem; }
.search-results { display: none; margin-bottom: 1.5rem; padding: 1rem; border-radius: 0.6rem; border: 1px solid var(--accent); background: var(--surface-2); }
.search-results.open { display: block; }
.search-results h2 { margin: 0 0 0.65rem; font-size: 1rem; border: none; padding: 0; }
.search-hit { display: block; padding: 0.55rem 0.7rem; border-radius: 0.45rem; margin-bottom: 0.35rem; background: var(--surface); border: 1px solid var(--border); }
.search-hit:hover { border-color: var(--accent); text-decoration: none; }
.search-hit strong { display: block; color: var(--text); }
.search-hit span { font-size: 0.82rem; color: var(--muted); }
@media (max-width: 860px) {
  .layout { grid-template-columns: 1fr; padding: 1rem; }
  .sidebar { position: static; max-height: 18rem; }
  .content { padding: 1.25rem; }
}
@media print { .topbar, .sidebar, .pager, .copy-btn { display: none !important; } .layout { display: block; } .content { border: none; box-shadow: none; } }
`;

const APP_JS = `(() => {
  const root = document.documentElement;
  const saved = localStorage.getItem('m9-docs-theme');
  if (saved === 'dark' || (!saved && window.matchMedia('(prefers-color-scheme: dark)').matches)) {
    root.setAttribute('data-theme', 'dark');
  }
  const themeBtn = document.getElementById('theme-toggle');
  if (themeBtn) {
    const syncLabel = () => {
      themeBtn.textContent = root.getAttribute('data-theme') === 'dark' ? 'Light' : 'Dark';
    };
    syncLabel();
    themeBtn.addEventListener('click', () => {
      const next = root.getAttribute('data-theme') === 'dark' ? 'light' : 'dark';
      root.setAttribute('data-theme', next);
      localStorage.setItem('m9-docs-theme', next);
      syncLabel();
    });
  }

  // Copy buttons for fenced code blocks
  document.querySelectorAll('[data-copy]').forEach((btn) => {
    btn.addEventListener('click', async () => {
      const code = btn.closest('.code-wrap')?.querySelector('pre code')?.textContent ?? '';
      try {
        await navigator.clipboard.writeText(code);
        btn.textContent = 'Copied!';
        setTimeout(() => (btn.textContent = 'Copy'), 1400);
      } catch {
        btn.textContent = 'Failed';
      }
    });
  });

  // Live instant search across sidebar links + full-text JSON search index
  const searchInput = document.getElementById('docs-search');
  const navLinks = Array.from(document.querySelectorAll('[data-nav-guide]'));
  const navGroups = Array.from(document.querySelectorAll('[data-nav-group]'));
  const navEmpty = document.getElementById('nav-empty');
  const resultsBox = document.getElementById('search-results');
  const resultsList = document.getElementById('search-results-list');
  const prefix = document.body.dataset.prefix || './';
  let fullIndex = null;

  async function ensureIndex() {
    if (fullIndex) return fullIndex;
    try {
      const res = await fetch(prefix + 'search-index.json');
      if (res.ok) fullIndex = await res.json();
    } catch { /* offline fallback uses data-search attrs */ }
    return fullIndex;
  }

  if (searchInput) {
    searchInput.addEventListener('input', async () => {
      const q = searchInput.value.trim().toLowerCase();
      let visibleCount = 0;

      for (const item of navLinks) {
        const hay = (item.dataset.search || '').toLowerCase();
        const show = !q || hay.includes(q);
        item.style.display = show ? '' : 'none';
        if (show) visibleCount++;
      }
      for (const grp of navGroups) {
        const hasVisible = Array.from(grp.querySelectorAll('[data-nav-guide]')).some((el) => el.style.display !== 'none');
        grp.style.display = hasVisible ? '' : 'none';
      }
      if (navEmpty) navEmpty.style.display = visibleCount === 0 ? 'block' : 'none';

      if (!q) {
        resultsBox?.classList.remove('open');
        return;
      }

      const idx = await ensureIndex();
      if (idx && resultsBox && resultsList) {
        const hits = idx.filter((g) =>
          (g.title + ' ' + g.category + ' ' + g.summary + ' ' + g.text).toLowerCase().includes(q)
        );
        resultsList.innerHTML = hits.length
          ? hits
              .slice(0, 10)
              .map(
                (h) =>
                  '<a class="search-hit" href="' +
                  prefix +
                  'guides/' +
                  encodeURIComponent(h.id) +
                  '.html"><strong>' +
                  h.title.replace(/</g, '&lt;') +
                  '</strong><span>' +
                  h.category.replace(/</g, '&lt;') +
                  ' — ' +
                  h.summary.replace(/</g, '&lt;') +
                  '</span></a>'
              )
              .join('')
          : '<p style="margin:0;color:var(--muted)">No matching documentation guides found.</p>';
        resultsBox.classList.add('open');
      }
    });
  }
})();
`;

function buildSidebarHtml(guides, activeId, prefix) {
	const byCat = new Map();
	for (const g of guides) {
		if (!byCat.has(g.category)) byCat.set(g.category, []);
		byCat.get(g.category).push(g);
	}
	const parts = [];
	for (const [cat, items] of byCat.entries()) {
		const lis = items
			.map((g) => {
				const href = `${prefix}guides/${g.id}.html`;
				const cls = g.id === activeId ? 'nav-link active' : 'nav-link';
				const searchText = `${g.title} ${g.category} ${g.summary} ${g.body.slice(0, 600)}`;
				return `<li data-nav-guide data-search="${escapeHtml(searchText)}"><a class="${cls}" href="${href}">${escapeHtml(g.title)}</a></li>`;
			})
			.join('\n');
		parts.push(
			`<div data-nav-group><div class="nav-group-label">${escapeHtml(cat)}</div><ul class="nav-list">${lis}</ul></div>`
		);
	}
	parts.push('<div id="nav-empty" class="nav-empty">No guides match your search.</div>');
	return parts.join('\n');
}

function buildShowcaseHtml(prefix) {
	if (!SITE_MODE) return '';
	const screenshots = [
		['dashboard-light.png', 'Executive Dashboard (Light)'],
		['dashboard-dark.png', 'Executive Dashboard (Dark)'],
		['cluster-images-light.png', 'Image Scanning & CycloneDX SBOMs'],
		['gatekeeper-light.png', 'OPA Gatekeeper v3 Rego v1'],
		['kubesec-light.png', 'Native Rust Kubesec Scoring'],
		['reports-light.png', 'Security Reports & SARIF 2.1.0']
	];
	const gallery = screenshots
		.filter(([file]) => fs.existsSync(path.join(DOCS_DIR, 'static', 'images', 'generated', file)))
		.map(
			([file, caption]) =>
				`<figure><img src="${prefix}media/screenshots/${file}" alt="${escapeHtml(caption)}" loading="lazy" class="doc-img" /><figcaption>${escapeHtml(caption)}</figcaption></figure>`
		)
		.join('\n');

	const demoExists = fs.existsSync(path.join(DOCS_DIR, 'assets', 'm9sweeper-v2-demo.gif'));
	return `
<div class="divider"></div>
<h2>Interactive Walkthrough</h2>
${demoExists ? `<div class="hero-media"><img src="${prefix}media/m9sweeper-v2-demo.gif" alt="m9sweeper v2 Walkthrough Demo" /></div>` : ''}
${gallery ? `<div class="gallery">${gallery}</div>` : ''}`;
}

function renderPage({ guides, guide, isIndex }) {
	const prefix = isIndex ? './' : '../';
	const idx = guides.findIndex((g) => g.id === guide.id);
	const prev = idx > 0 ? guides[idx - 1] : null;
	const next = idx >= 0 && idx < guides.length - 1 ? guides[idx + 1] : null;
	const logoHtml =
		SITE_MODE && fs.existsSync(path.join(REPO_ROOT, 'assets', 'logo.png'))
			? `<img src="${prefix}media/logo.png" alt="m9sweeper logo" />`
			: '';

	const navButtons = SITE_MODE
		? `<a href="https://github.com/m9sweeper/m9sweeper" target="_blank" rel="noopener noreferrer" class="btn">GitHub</a>
		   <a href="${prefix}index.yaml" class="btn">Helm Repo</a>`
		: `<a href="/doc/" class="btn">OpenAPI</a>
		   <a href="/" class="btn btn-primary">Open App</a>`;

	const pagerHtml = `<nav class="pager" aria-label="Guide navigation">
		${prev ? `<a href="${prefix}guides/${prev.id}.html"><small>&larr; Previous</small><strong>${escapeHtml(prev.title)}</strong></a>` : '<span></span>'}
		${next ? `<a href="${prefix}guides/${next.id}.html" style="text-align:right"><small>Next &rarr;</small><strong>${escapeHtml(next.title)}</strong></a>` : '<span></span>'}
	</nav>`;

	return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>${escapeHtml(guide.title)} — m9sweeper v2 Docs</title>
  <meta name="description" content="${escapeHtml(guide.summary)}" />
  <link rel="stylesheet" href="${prefix}styles.css" />
</head>
<body data-prefix="${prefix}">
  <header class="topbar">
    <a class="brand" href="${prefix}index.html">
      ${logoHtml}
      <span>m9sweeper v2 Docs</span>
      <span class="badge">K8s 1.31–1.38</span>
      <span class="badge badge-outline">${guides.length} Guides</span>
    </a>
    <div class="controls">
      <input id="docs-search" type="search" class="search-input" placeholder="Search docs..." aria-label="Search documentation" />
      <button id="theme-toggle" type="button" class="btn" aria-label="Toggle color theme">Dark</button>
      ${navButtons}
    </div>
  </header>

  <div class="layout">
    <aside class="sidebar" aria-label="Documentation sections">
      ${buildSidebarHtml(guides, guide.id, prefix)}
    </aside>

    <main class="content">
      <section id="search-results" class="search-results" aria-live="polite">
        <h2>Search Results</h2>
        <div id="search-results-list"></div>
      </section>
      <span class="badge badge-outline">${escapeHtml(guide.category)}</span>
      <h1>${escapeHtml(guide.title)}</h1>
      <p class="lead">${escapeHtml(guide.summary)}</p>
      <div class="divider"></div>
      <article>
        ${guide.html}
      </article>
      ${isIndex ? buildShowcaseHtml(prefix) : ''}
      ${pagerHtml}
    </main>
  </div>

  <script src="${prefix}app.js" defer></script>
</body>
</html>
`;
}

function writeWithPrecompress(filePath, content) {
	const buf = Buffer.from(content, 'utf8');
	fs.mkdirSync(path.dirname(filePath), { recursive: true });
	fs.writeFileSync(filePath, buf);
	if (!SITE_MODE) {
		const br = zlib.brotliCompressSync(buf, {
			params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 }
		});
		const gz = zlib.gzipSync(buf, { level: 9 });
		fs.writeFileSync(`${filePath}.br`, br);
		fs.writeFileSync(`${filePath}.gz`, gz);
	}
}

function copyDir(src, dest) {
	if (!fs.existsSync(src)) return;
	fs.mkdirSync(dest, { recursive: true });
	for (const entry of fs.readdirSync(src, { withFileTypes: true })) {
		const s = path.join(src, entry.name);
		const d = path.join(dest, entry.name);
		if (entry.isDirectory()) copyDir(s, d);
		else fs.copyFileSync(s, d);
	}
}

function main() {
	const started = Date.now();
	const guides = loadGuides();

	if (CHECK_ONLY) {
		console.log(`docs check passed: ${guides.length} Markdown guides validated (${Date.now() - started}ms)`);
		return;
	}

	fs.rmSync(OUT_DIR, { recursive: true, force: true });
	fs.mkdirSync(path.join(OUT_DIR, 'guides'), { recursive: true });

	writeWithPrecompress(path.join(OUT_DIR, 'styles.css'), STYLES_CSS);
	writeWithPrecompress(path.join(OUT_DIR, 'app.js'), APP_JS);

	const searchIndex = guides.map((g) => ({
		id: g.id,
		category: g.category,
		title: g.title,
		summary: g.summary,
		text: g.body.replace(/```[\s\S]*?```/g, ' ').replace(/\s+/g, ' ').trim()
	}));
	writeWithPrecompress(path.join(OUT_DIR, 'search-index.json'), JSON.stringify(searchIndex));

	// Render root index.html (Overview guide) + individual guides/<id>.html pages
	writeWithPrecompress(
		path.join(OUT_DIR, 'index.html'),
		renderPage({ guides, guide: guides[0], isIndex: true })
	);
	for (const guide of guides) {
		writeWithPrecompress(
			path.join(OUT_DIR, 'guides', `${guide.id}.html`),
			renderPage({ guides, guide, isIndex: false })
		);
	}

	if (SITE_MODE) {
		// Standalone GitHub Pages site: include .nojekyll + visual media assets
		fs.writeFileSync(path.join(OUT_DIR, '.nojekyll'), '');
		const mediaDir = path.join(OUT_DIR, 'media');
		fs.mkdirSync(mediaDir, { recursive: true });
		const logoSrc = path.join(REPO_ROOT, 'assets', 'logo.png');
		if (fs.existsSync(logoSrc)) fs.copyFileSync(logoSrc, path.join(mediaDir, 'logo.png'));
		const gifSrc = path.join(DOCS_DIR, 'assets', 'm9sweeper-v2-demo.gif');
		if (fs.existsSync(gifSrc)) fs.copyFileSync(gifSrc, path.join(mediaDir, 'm9sweeper-v2-demo.gif'));
		copyDir(path.join(DOCS_DIR, 'static', 'images', 'generated'), path.join(mediaDir, 'screenshots'));
	}

	console.log(
		`Built ${guides.length} Markdown guides -> ${path.relative(REPO_ROOT, OUT_DIR)}/ (${SITE_MODE ? 'GitHub Pages site' : 'embedded .br+.gz'}) in ${Date.now() - started}ms`
	);
}

main();
