import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import {
  cpSync,
  readFileSync,
  writeFileSync,
  mkdirSync,
  copyFileSync,
  readdirSync,
} from 'node:fs'
import { dirname, basename, join, posix, resolve } from 'node:path'
import { load } from 'cheerio'
import matter from 'gray-matter'
import { unified } from 'unified'
import parse from 'remark-parse'
import { visit } from 'unist-util-visit'

const docs = resolve('../..')
const baseline = process.env.DOCS_BASELINE || resolve('../dist')
const pin = JSON.parse(readFileSync('artwork.lock.json', 'utf8'))
const digest = (data) => createHash('sha256').update(data).digest('hex')
for (const [name, sha] of Object.entries(pin.files)) {
  if (digest(readFileSync(join('artwork', basename(name)))) !== sha)
    throw Error('Artwork drift: ' + name)
}
mkdirSync('static', { recursive: true })
for (const name of ['logo.svg', 'logo-dark.svg'])
  copyFileSync(join(docs, 'public', name), join('static', name))
for (const name of ['llms.txt', 'llms-full.txt'])
  copyFileSync(join(docs, '..', name), join('static', name))
copyFileSync('artwork/app.svg', 'static/family.svg')
writeFileSync(
  'static/studio.css',
  readFileSync('artwork/tokens.css', 'utf8').replaceAll(
    'data-dcc-theme',
    'data-theme',
  ),
)

function* sourceFiles(dir, prefix = '') {
  for (const item of readdirSync(dir, { withFileTypes: true })) {
    if (
      item.name.startsWith('.') ||
      ['node_modules', 'public'].includes(item.name)
    )
      continue
    const rel = prefix + item.name
    if (item.isDirectory()) yield* sourceFiles(join(dir, item.name), rel + '/')
    else if (rel.endsWith('.md')) yield rel
  }
}
const processor = unified().use(parse)
const routes = []
const files = [...sourceFiles(docs)].sort()
const dates = new Map()
let date
const log = execFileSync(
  'git',
  ['log', '--format=%cs', '--name-only', '--relative=docs', '--', 'docs'],
  { cwd: resolve(docs, '..'), encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 },
)
for (const entry of log.split(/\r?\n/)) {
  if (/^\d{4}-\d{2}-\d{2}$/.test(entry)) date = entry
  else if (entry && !dates.has(entry)) dates.set(entry, date)
}
for (const target of ['generated/en/assets', 'generated/assets'])
  cpSync(join(docs, 'assets'), target, { recursive: true })

const slug = (file) =>
  '/' +
  file
    .replace(/^zh\//, '')
    .replace(/(^|\/)index\.md$/, '$1')
    .replace(/\.md$/, '')
for (const file of files) {
  const locale = file.startsWith('zh/') ? 'zh' : 'en'
  const path = file.replace(/^zh\//, '')
  const source = readFileSync(join(docs, file), 'utf8').replaceAll('\r\n', '\n')
  const { data, content } = matter(source)
  const page = load(
    readFileSync(join(baseline, file.replace(/\.md$/, '.html'))),
  )
  const anchors = page('main :header[id]')
    .map((_, e) => page(e).attr('id'))
    .get()
  const target = join('generated', locale, path)
  const tree = processor.parse(content)
  const patches = []
  const codeLines = new Set()
  let heading = 0
  visit(tree, (node) => {
    if (node.type === 'code') {
      for (let n = node.position.start.line; n <= node.position.end.line; n++)
        codeLines.add(n)
    }
    if (node.type === 'heading') {
      const id = anchors[heading++]
      if (!id) return
      const end = node.position.end.offset
      if (!content.slice(node.position.start.offset, end).includes('{#'))
        patches.push([end, end, ' {#' + id + '}'])
    }
    if (
      !['link', 'image', 'definition'].includes(node.type) ||
      !node.url ||
      /^(?:[a-z]+:|#|\/\/)/i.test(node.url)
    )
      return
    const [dest, hash] = node.url.split('#')
    const rel = dest.startsWith('/')
      ? dest.slice(1)
      : posix.join(posix.dirname(file), dest)
    let url
    if (/\.(json|ya?ml)$/i.test(dest))
      url =
        'https://github.com/dcc-mcp/dcc-mcp-core/blob/main/' +
        posix.join('docs', rel)
    else if (
      !dest.startsWith('/') &&
      files.includes(rel + '.md') &&
      rel.startsWith('zh/') !== (locale === 'zh')
    ) {
      url = 'pathname:///dcc-mcp-core/' + rel
    } else if (rel.endsWith('.md') && files.includes(rel)) {
      const sameLocale = rel.startsWith('zh/') === (locale === 'zh')
      url = sameLocale
        ? slug(rel)
        : 'pathname:///dcc-mcp-core/' +
          (rel.startsWith('zh/') ? 'zh/' : '') +
          slug(rel).slice(1)
    } else if (locale === 'zh' && dest.startsWith('/zh/')) url = dest.slice(3)
    else if (
      locale === 'zh' &&
      dest.startsWith('/') &&
      files.includes(rel + '.md')
    )
      url = 'pathname:///dcc-mcp-core/' + rel
    if (!url) return
    const [start, end] = [node.position.start.offset, node.position.end.offset]
    const idx = content.slice(start, end).lastIndexOf(node.url)
    if (idx >= 0)
      patches.push([
        start + idx,
        start + idx + node.url.length,
        url + (hash ? '#' + hash : ''),
      ])
  })
  let text = content
  for (const [start, end, replacement] of patches.sort((a, b) => b[0] - a[0]))
    text = text.slice(0, start) + replacement + text.slice(end)
  let verbatim = false
  text = text
    .split('\n')
    .map((line, i) => {
      if (codeLines.has(i + 1)) return line
      if (/^:{3,}\s*v-pre\s*$/.test(line)) {
        verbatim = true
        return ''
      }
      if (verbatim && /^:{3,}\s*$/.test(line)) {
        verbatim = false
        return ''
      }
      return line.replace(
        /^(:{3,})\s+(tip|warning|info)(?:\s+(.+))?\s*$/,
        (_, fence, type, title) =>
          fence + type + (title ? '[' + title + ']' : ''),
      )
    })
    .join('\n')
  if (data.hero) {
    const { hero, features = [] } = data
    const actions = hero.actions
      .map(
        (a) =>
          '[' +
          a.text +
          '](' +
          (a.link.startsWith('/') ? '/dcc-mcp-core' : '') +
          a.link +
          ')',
      )
      .join(' · ')
    text = [
      '# DCC Buddy · Core',
      hero.text,
      hero.tagline,
      actions,
      ...features.map((f) => '## ' + f.title + '\n\n' + f.details),
      text,
    ].join('\n\n')
  }
  const sourceTime = dates.get(file)
  const meta = { slug: slug(file), description: data.description }
  if (sourceTime) meta.last_update = { date: sourceTime }
  mkdirSync(dirname(target), { recursive: true })
  writeFileSync(target, '---\n' + JSON.stringify(meta) + '\n---\n\n' + text)
  routes.push({
    file,
    locale,
    path:
      '/dcc-mcp-core/' + (locale === 'zh' ? 'zh/' : '') + slug(file).slice(1),
    sha256: digest(source),
    anchors,
  })
}
writeFileSync('routes.json', JSON.stringify(routes, null, 2))
console.log('Prepared', routes.length, 'documents')

const links = {}
const paths = new Set(routes.map((r) => r.path))
for (const { path, locale } of routes) {
  const destination = locale === 'zh' ? '/dcc-mcp-core/' : '/dcc-mcp-core/zh/'
  const sibling = destination + path.replace(/^\/dcc-mcp-core\/(zh\/)?/, '')
  links[path] = paths.has(sibling) ? sibling : destination
}
writeFileSync('generated/locale-links.json', JSON.stringify(links))
