import React from 'react'
import { useLocation } from '@docusaurus/router'
import types from '@theme-original/NavbarItem/ComponentTypes'
import routes from '../../../generated/locale-links.json'

function LocaleLink({ mobile }) {
  const { pathname } = useLocation()
  const zh = pathname.startsWith('/dcc-mcp-core/zh/')
  const href = routes[pathname] || (zh ? '/dcc-mcp-core/' : '/dcc-mcp-core/zh/')
  const link = (
    <a
      className={mobile ? 'menu__link' : 'navbar__item navbar__link'}
      href={href}
      lang={zh ? 'en' : 'zh-CN'}
    >
      {zh ? 'English' : '简体中文'}
    </a>
  )
  return mobile ? <li className="menu__list-item">{link}</li> : link
}
export default { ...types, 'custom-locale': LocaleLink }
