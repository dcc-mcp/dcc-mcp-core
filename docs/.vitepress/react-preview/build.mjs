import { execFileSync } from 'node:child_process'
import './prepare.mjs'

for (const locale of ['en', 'zh']) {
  const output = locale === 'en' ? 'build' : 'build/zh'
  execFileSync(
    process.execPath,
    [
      'node_modules/@docusaurus/core/bin/docusaurus.mjs',
      'build',
      '--out-dir',
      output,
    ],
    {
      stdio: 'inherit',
      env: { ...process.env, PILOT_LOCALE: locale },
    },
  )
}
await import('./verify.mjs')
