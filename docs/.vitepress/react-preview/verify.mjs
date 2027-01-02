import { readFileSync, existsSync } from 'node:fs'
import { load } from 'cheerio'
import { join } from 'node:path'
import { createHash } from 'node:crypto'
import assert from 'node:assert/strict'

const base = '/dcc-mcp-core/'
const origin = 'https://dcc-mcp.github.io'
const routes = JSON.parse(readFileSync('routes.json', 'utf8'))
const problems = []
const paths = new Map()
const normalize = (path) =>
  decodeURI(path)
    .replace(/\.html$/, '')
    .replace(/\/$/, '')
const publicPath = (path) => join('build', decodeURI(path).slice(base.length))
let headings = 0
for (const route of routes) {
  const file = join('../..', route.file)
  const digest = createHash('sha256')
    .update(readFileSync(file, 'utf8').replaceAll('\r\n', '\n'))
    .digest('hex')
  assert.equal(
    digest,
    route.sha256,
    'Source changed during build: ' + route.file,
  )
  const output =
    publicPath(route.path) +
    (route.path.endsWith('/') ? '/index.html' : '.html')
  const $ = load(readFileSync(output))
  const ids = new Set(
    $('[id]')
      .map((_, node) => $(node).attr('id'))
      .get(),
  )
  const links = $('a[href],img[src]')
    .map((_, node) => $(node).attr('href') || $(node).attr('src'))
    .get()
  for (const id of route.anchors)
    if (!ids.has(id)) problems.push([route.file, 'missing heading', id])
  headings += route.anchors.length
  const key = normalize(route.path)
  if (paths.has(key)) problems.push([route.file, 'duplicate path'])
  const canonical = $('link[rel=canonical]').attr('href')
  if (!canonical || normalize(new URL(canonical).pathname) !== key)
    problems.push([route.file, 'canonical', canonical])
  paths.set(key, { ids, links, route })
}
for (const { links, route } of paths.values()) {
  for (const href of links) {
    const url = new URL(href, origin + route.path)
    if (url.origin !== origin) continue
    const target = paths.get(normalize(url.pathname))
    if (target) {
      if (url.hash && !target.ids.has(decodeURIComponent(url.hash.slice(1))))
        problems.push([route.file, 'anchor', href])
    } else if (
      !url.pathname.startsWith(base) ||
      !existsSync(publicPath(url.pathname))
    ) {
      problems.push([route.file, 'path', href])
    }
  }
}
for (const locale of ['', 'zh/']) {
  for (const item of [
    'llms.txt',
    'llms-full.txt',
    'search-index.json',
    'sitemap.xml',
  ]) {
    assert(
      readFileSync('build/' + locale + item).length,
      'Missing ' + locale + item,
    )
  }
}
function luminance(hex) {
  const channels = hex.match(/[a-f0-9]{2}/gi).map((x) => parseInt(x, 16) / 255)
  const [r, g, b] = channels.map((c) =>
    c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4,
  )
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}
const css = readFileSync('static/studio.css', 'utf8')
for (const theme of ['light', 'dark']) {
  const body = css.split('[data-theme="' + theme + '"] {')[1].split('}')[0]
  const values = Object.fromEntries(
    [...body.matchAll(/--dcc-([a-z-]+):\s*(#[a-f0-9]{6});/gi)].map(
      ([, k, v]) => [k, luminance(v)],
    ),
  )
  for (const fg of ['text', 'secondary', 'link', 'focus', 'on-action']) {
    const bg = fg === 'on-action' ? 'action' : 'panel'
    const ratio =
      (Math.max(values[fg], values[bg]) + 0.05) /
      (Math.min(values[fg], values[bg]) + 0.05)
    assert(
      ratio >= (fg === 'focus' ? 3 : 4.5),
      theme + ' ' + fg + ' contrast ' + ratio,
    )
  }
}
console.log({ documents: paths.size, headings, problems: problems.length })
if (problems.length) {
  console.error(problems.slice(0, 15))
  process.exitCode = 1
}
