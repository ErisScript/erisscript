/// <reference types="vite/client" />

declare module '*?raw' {
  const source: string
  export default source
}

declare module '*.vue' {
  import type { DefineComponent } from 'vue'
  const component: DefineComponent
  export default component
}

declare const __VERSION_ROUTES__: string[]
declare const __SITE_URL__: string
