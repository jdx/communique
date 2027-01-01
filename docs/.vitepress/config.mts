import { defineConfig } from "vitepress";

import spec from "../cli/commands.json";

interface Cmd {
  name: string;
  full_cmd: string[];
  subcommands: Record<string, Cmd>;
  hide?: boolean;
}

function getCommands(cmd: Cmd): string[][] {
  const commands: string[][] = [];
  for (const [, sub] of Object.entries(cmd.subcommands)) {
    if (sub.hide) continue;
    commands.push(sub.full_cmd);
    commands.push(...getCommands(sub));
  }
  return commands;
}

const commands = getCommands(spec.cmd);
const siteUrl = "https://communique.jdx.dev";
const siteDescription =
  "Security-first release toolkit: cut release branches, enforce PR changelogs, review changes and dependencies for malware, confirm releases with a passkey, sign macOS binaries, and generate AI release notes.";

export default defineConfig({
  title: "communiqué",
  description: siteDescription,
  appearance: "force-dark",
  cleanUrls: true,
  lastUpdated: true,
  sitemap: { hostname: siteUrl },

  head: [
    [
      "script",
      {},
      `(function () {
  try {
    var d = document.documentElement;
    var c = JSON.parse(localStorage.getItem("jdx-banner-cache") || "null");
    var expires = c && c.expires ? Date.parse(c.expires) : NaN;
    var now = Date.now();
    var metadataValid =
      c &&
      typeof c.id === "string" &&
      typeof c.height === "string" &&
      /^[1-9]\\d*(?:\\.\\d+)?px$/.test(c.height) &&
      Number.isFinite(c.width) &&
      typeof c.fontSize === "string" &&
      Number.isFinite(c.pixelRatio) &&
      Number.isFinite(c.cachedAt) &&
      c.cachedAt <= now &&
      now - c.cachedAt < 300000 &&
      (!c.expires || (typeof c.expires === "string" && Number.isFinite(expires) && now < expires));
    var contextMatches =
      metadataValid &&
      c.width === innerWidth &&
      c.fontSize === getComputedStyle(d).fontSize &&
      c.pixelRatio === devicePixelRatio;
    if (contextMatches && localStorage.getItem("jdx-banner-dismissed") !== c.id)
      d.style.setProperty("--vp-layout-top-height", c.height);
    else if (c && !metadataValid)
      localStorage.removeItem("jdx-banner-cache");
  } catch (e) {}
})();`,
    ],
    ["link", { rel: "icon", href: "/favicon.ico", sizes: "48x48" }],
    ["link", { rel: "icon", href: "/favicon.svg", type: "image/svg+xml" }],
    ["link", { rel: "apple-touch-icon", href: "/apple-touch-icon.png" }],
    ["link", { rel: "manifest", href: "/site.webmanifest" }],
    ["meta", { name: "theme-color", content: "#b967ff" }],
    [
      "meta",
      {
        property: "og:title",
        content: "communiqué — Security-first release toolkit",
      },
    ],
    [
      "meta",
      {
        property: "og:description",
        content: siteDescription,
      },
    ],
    ["meta", { property: "og:type", content: "website" }],
    ["meta", { property: "og:site_name", content: "communiqué" }],
    ["meta", { property: "og:locale", content: "en_US" }],
    [
      "meta",
      { property: "og:image", content: "https://communique.jdx.dev/og.png" },
    ],
    ["meta", { property: "og:image:width", content: "1200" }],
    ["meta", { property: "og:image:height", content: "630" }],
    [
      "meta",
      {
        property: "og:image:alt",
        content: "communiqué — Security-first release toolkit",
      },
    ],
    ["meta", { name: "twitter:card", content: "summary_large_image" }],
    ["meta", { name: "twitter:site", content: "@jdxcode" }],
    [
      "meta",
      { name: "twitter:image", content: "https://communique.jdx.dev/og.png" },
    ],
    [
      "meta",
      {
        name: "twitter:image:alt",
        content: "communiqué — Security-first release toolkit",
      },
    ],
  ],

  markdown: {
    config(md) {
      // Vue would replace the {{ }} of a template, even inside `code`.
      const inlineCode = md.renderer.rules.code_inline!;
      md.renderer.rules.code_inline = (...args) =>
        inlineCode(...args).replace("<code", "<code v-pre");
    },
  },

  transformHead({ pageData, title, description }) {
    const url = new URL(
      pageData.relativePath.replace(/index\.md$/, "").replace(/\.md$/, ""),
      `${siteUrl}/`,
    ).toString();

    return [
      ["link", { rel: "canonical", href: url }],
      ["meta", { property: "og:url", content: url }],
      ["meta", { property: "og:title", content: title }],
      ["meta", { property: "og:description", content: description }],
      ["meta", { name: "twitter:title", content: title }],
      ["meta", { name: "twitter:description", content: description }],
      [
        "script",
        { type: "application/ld+json" },
        JSON.stringify({
          "@context": "https://schema.org",
          "@type": "WebPage",
          name: title,
          description,
          url,
          isPartOf: { "@type": "WebSite", name: "communiqué", url: siteUrl },
        }),
      ],
    ];
  },

  themeConfig: {
    logo: "/logo.svg",

    nav: [
      { text: "Guide", link: "/guide/getting-started" },
      { text: "Release Pipeline", link: "/guide/release-branches" },
      { text: "Security & Site", link: "/guide/release-site" },
      { text: "Release Notes", link: "/guide/release-notes" },
      { text: "CLI", link: "/cli/" },
    ],

    sidebar: [
      {
        text: "Start Here",
        items: [
          { text: "Getting Started", link: "/guide/getting-started" },
          { text: "Configuration", link: "/guide/configuration" },
        ],
      },
      {
        text: "Release Pipeline",
        items: [
          { text: "Release Branches", link: "/guide/release-branches" },
          { text: "Shared Workflows", link: "/guide/shared-workflows" },
          { text: "Signing for macOS", link: "/guide/signing-macos" },
          { text: "Release Plan (Experimental)", link: "/guide/release-plan" },
        ],
      },
      {
        text: "Security & Approval",
        items: [
          { text: "Release Review", link: "/guide/review" },
          { text: "Release Site", link: "/guide/release-site" },
        ],
      },
      {
        text: "Changelogs & Notes",
        items: [
          { text: "Changelog Entries", link: "/guide/changelog" },
          { text: "AI Release Notes", link: "/guide/release-notes" },
        ],
      },
      {
        text: "CI & Forges",
        items: [
          { text: "GitHub Actions", link: "/guide/github-actions" },
          { text: "GitLab", link: "/guide/gitlab" },
        ],
      },
      {
        text: "Project",
        items: [{ text: "Contributing", link: "/contributing" }],
      },
      {
        text: "CLI Reference",
        link: "/cli/",
        collapsed: true,
        items: commands.map((cmd) => ({
          text: cmd.join(" "),
          link: `/cli/${cmd.join("/")}`,
        })),
      },
    ],

    socialLinks: [
      { icon: "github", link: "https://github.com/jdx/communique" },
    ],

    editLink: {
      pattern: "https://github.com/jdx/communique/edit/main/docs/:path",
      text: "Edit this page on GitHub",
    },

    search: {
      provider: "local",
    },

    footer: false,
  },
});
