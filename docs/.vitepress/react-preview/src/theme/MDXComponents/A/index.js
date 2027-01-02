import React from 'react'
import Link from '@theme-original/MDXComponents/A'

export default function DocumentLink({ href, ...props }) {
  // The other language has its own router and search index.
  if (href?.startsWith('pathname:///dcc-mcp-core/')) {
    return <a href={href.slice('pathname://'.length)} {...props} />
  }
  return <Link href={href} {...props} />
}
