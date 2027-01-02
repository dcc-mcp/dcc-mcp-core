import { dataSymbol, useData, type Theme } from 'vitepress'
import DefaultTheme from 'vitepress/theme'
import { computed, defineComponent, h, provide } from 'vue'
import './studio.css'

export default {
  extends: DefaultTheme,
  Layout: defineComponent({
    setup() {
      const data = useData()
      // Keep matching translations deep-linked. English-only pages use the
      // target locale homepage instead of a nonexistent translated route.
      const missing = computed(() => data.frontmatter.value.hasTranslation === false)
      provide(dataSymbol, {
        ...data,
        theme: computed(() => missing.value
          ? { ...data.theme.value, i18nRouting: false }
          : data.theme.value),
      })
      return () => h(DefaultTheme.Layout)
    },
  }),
} satisfies Theme
