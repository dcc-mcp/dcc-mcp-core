import React from 'react'
import Heading from '@theme-original/Heading'

export default function AnchoredHeading(props) {
  if (props.as === 'h1' && props.id) {
    const { as, ...heading } = props
    return <h1 {...heading} />
  }
  return <Heading {...props} />
}
