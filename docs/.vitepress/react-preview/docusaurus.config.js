const zh = process.env.PILOT_LOCALE === 'zh'
const locale = zh ? 'zh' : 'en'
const baseUrl = '/dcc-mcp-core/' + (zh ? 'zh/' : '')

module.exports = {
  title: 'DCC Buddy · Core',
  url: 'https://dcc-mcp.github.io',
  baseUrl,
  favicon: 'family.svg',
  trailingSlash: false,
  i18n: { defaultLocale: locale, locales: [locale] },
  organizationName: 'dcc-mcp',
  projectName: 'dcc-mcp-core',
  markdown: { format: 'md', hooks: { onBrokenMarkdownLinks: 'throw' } },
  onBrokenLinks: 'throw',
  onBrokenAnchors: 'throw',
  presets: [
    [
      'classic',
      {
        docs: {
          routeBasePath: '/',
          path: 'generated/' + locale,
          sidebarPath: require.resolve('./sidebars.cjs'),
          showLastUpdateTime: true,
          editUrl: ({ docPath }) =>
            'https://github.com/dcc-mcp/dcc-mcp-core/edit/main/docs/' +
            (zh ? 'zh/' : '') +
            docPath,
        },
        blog: false,
        theme: { customCss: require.resolve('./src/studio.css') },
        sitemap: { lastmod: 'date', changefreq: null, priority: null },
      },
    ],
  ],
  themes: [
    [
      '@easyops-cn/docusaurus-search-local',
      {
        hashed: true,
        docsDir: 'generated/' + locale,
        language: zh ? ['en', 'zh'] : ['en'],
        docsRouteBasePath: '/',
        indexBlog: false,
      },
    ],
  ],
  themeConfig: {
    colorMode: { respectPrefersColorScheme: true },
    navbar: {
      title: 'DCC Buddy · Core',
      logo: { src: 'family.svg', alt: '' },
      items: [
        {
          to: '/guide/getting-started',
          label: zh ? '入门' : 'Guide',
          position: 'left',
        },
        { to: '/api/models', label: 'API', position: 'left' },
        { type: 'custom-locale', position: 'right' },
        {
          href: 'https://github.com/dcc-mcp/dcc-mcp-core',
          label: 'GitHub',
          position: 'right',
        },
      ],
    },
  },
}
