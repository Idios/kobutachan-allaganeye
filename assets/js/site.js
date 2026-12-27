/* ALLAGAN EYE documentation site behaviour. */

const ALERT_LABELS = {
  NOTE: "注記",
  TIP: "ヒント",
  IMPORTANT: "重要",
  WARNING: "警告",
  CAUTION: "注意",
};

const ALERT_PATTERN = /^\s*\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]\s*/;

/* Mobile navigation ----------------------------------------------------- */

const navToggle = document.querySelector(".nav-toggle");
const siteNav = document.getElementById("site-nav");

if (navToggle && siteNav) {
  navToggle.addEventListener("click", () => {
    const open = siteNav.classList.toggle("open");
    navToggle.setAttribute("aria-expanded", String(open));
  });
}

/* Relative Markdown links ----------------------------------------------
 *
 * GitHub renders `*.md` links and raw HTML alike.  On the generated site,
 * Markdown links are rewritten by jekyll-relative-links, but links embedded in
 * HTML (the README uses several) are not.  Rewrite them here.
 */

const currentLocation = window.location;
const basePath = document.body.dataset.basePath || "";
const githubBase = document.body.dataset.githubBase || "";
const EXCLUDED_SITE_PATHS = new Set([
  "/CHANGELOG.md",
  "/docs/ci-security-audit.md",
  "/.markdownlint-cli2.yaml",
]);
const EXCLUDED_SITE_PREFIXES = ["/docs/superpowers/", "/functions/", "/.github/", "/.agents/"];

document.querySelectorAll(".prose a[href]").forEach((link) => {
  const raw = link.getAttribute("href");
  if (!raw || raw.startsWith("#") || raw.startsWith("mailto:") || raw.startsWith("javascript:")) {
    return;
  }

  let url;
  try {
    url = new URL(raw, currentLocation.href);
  } catch {
    return;
  }

  if (url.origin !== currentLocation.origin) {
    return;
  }

  let pathname;
  try {
    pathname = decodeURIComponent(url.pathname);
  } catch {
    pathname = url.pathname;
  }

  const sitePath =
    basePath && pathname.startsWith(basePath) ? pathname.slice(basePath.length) : pathname;
  // jekyll-relative-links has already rewritten `.md` to `.html`; compare and
  // link against the Markdown filename that exists on GitHub.
  const repoPath = sitePath.endsWith(".html") ? `${sitePath.slice(0, -5)}.md` : sitePath;
  const isExcluded =
    EXCLUDED_SITE_PATHS.has(repoPath) ||
    EXCLUDED_SITE_PREFIXES.some((prefix) => repoPath.startsWith(prefix));

  // Pages excluded from the site are still useful from the developer docs.
  // Send readers to the same commit on GitHub instead of a 404.
  if (isExcluded) {
    if (githubBase) {
      const githubPath = repoPath.split("/").map(encodeURIComponent).join("/");
      link.href = `${githubBase}${githubPath}${url.hash}`;
      link.target = "_blank";
      link.rel = "noopener";
    }
    return;
  }

  if (url.pathname.endsWith(".md")) {
    url.pathname = `${url.pathname.slice(0, -3)}.html`;
    link.href = url.href;
  }
});

/* GitHub-flavoured alerts ------------------------------------------------
 *
 * Kramdown renders `> [!WARNING]` as a plain blockquote.  Turn the marker
 * into a labelled callout.
 */

document.querySelectorAll(".prose blockquote").forEach((blockquote) => {
  const firstParagraph = blockquote.querySelector("p");
  if (!firstParagraph) {
    return;
  }

  const match = firstParagraph.textContent.match(ALERT_PATTERN);
  if (!match) {
    return;
  }

  const type = match[1];
  blockquote.classList.add("callout", `callout-${type.toLowerCase()}`);
  blockquote.dataset.label = ALERT_LABELS[type];

  const walker = document.createTreeWalker(firstParagraph, NodeFilter.SHOW_TEXT);
  let node = walker.nextNode();
  while (node) {
    const nodeMatch = node.nodeValue.match(ALERT_PATTERN);
    if (nodeMatch) {
      node.nodeValue = node.nodeValue.slice(nodeMatch[0].length);
      if (!node.nodeValue.trim()) {
        node.parentNode.removeChild(node);
      }
      break;
    }
    node = walker.nextNode();
  }

  while (firstParagraph.firstChild && firstParagraph.firstChild.nodeName === "BR") {
    firstParagraph.removeChild(firstParagraph.firstChild);
  }
});

/* Per-page table of contents -------------------------------------------- */

const tocContainer = document.getElementById("page-toc");
const tocList = document.getElementById("page-toc-list");
const mainContent = document.getElementById("main");

if (tocContainer && tocList && mainContent) {
  const headings = Array.from(mainContent.querySelectorAll("h2[id], h3[id]"));

  if (headings.length > 0) {
    const fragment = document.createDocumentFragment();

    headings.forEach((heading) => {
      const item = document.createElement("li");
      item.className = `toc-${heading.tagName.toLowerCase()}`;

      const link = document.createElement("a");
      link.href = `#${heading.id}`;
      link.textContent = heading.textContent.trim();

      item.appendChild(link);
      fragment.appendChild(item);
    });

    tocList.appendChild(fragment);
    tocContainer.hidden = false;
  }
}

/* Mermaid diagrams -------------------------------------------------------
 *
 * The README and several architecture docs use fenced `mermaid` blocks.
 * Mermaid is loaded lazily and pinned to an exact version.
 */

const MERMAID_VERSION = "12.4.1";
const MERMAID_URL = `https://cdn.jsdelivr.net/npm/mermaid@${MERMAID_VERSION}/dist/mermaid.esm.min.mjs`;

// Kramdown/Rouge puts `language-*` on the wrapper div (and sometimes on the
// code element), so cover both shapes.
const mermaidBlocks = Array.from(
  document.querySelectorAll(".language-mermaid code, pre > code.language-mermaid"),
);

if (mermaidBlocks.length > 0) {
  mermaidBlocks.forEach((block) => {
    const wrapper = block.closest("div.language-mermaid");
    const container = wrapper || block.closest(".highlight") || block.closest("pre");
    const diagram = document.createElement("div");

    diagram.className = "mermaid";
    diagram.textContent = block.textContent.replace(/%%\{[\s\S]*?\}%%\s*/g, "");

    if (container) {
      container.replaceWith(diagram);
    }
  });

  import(MERMAID_URL)
    .then(({ default: mermaid }) => {
      mermaid.initialize({
        startOnLoad: false,
        securityLevel: "antiscript",
        theme: "base",
        themeVariables: {
          background: "#0a0e14",
          primaryColor: "#0f1420",
          primaryTextColor: "#e8c47a",
          primaryBorderColor: "#c8a35c",
          lineColor: "#c8a35c",
          secondaryColor: "#0f1420",
          tertiaryColor: "#0a0e14",
          fontFamily: "Inter, Segoe UI, sans-serif",
        },
      });

      return mermaid.run({
        querySelector: ".mermaid",
        suppressErrors: true,
      });
    })
    .catch((error) => {
      console.warn("Mermaid diagrams could not be rendered.", error);
      document.querySelectorAll(".mermaid").forEach((node) => {
        node.classList.add("mermaid-error");
      });
    });
}
