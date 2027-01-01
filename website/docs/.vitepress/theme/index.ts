import type { Theme } from 'vitepress'
import DefaultTheme from 'vitepress/theme'
import Layout from './Layout.vue'
import VersionNav from './components/VersionNav.vue'
import VersionSwitcher from './components/VersionSwitcher.vue'
import VersionBanner from './components/VersionBanner.vue'
import HomePage from './components/HomePage.vue'
import DocsHome from './components/DocsHome.vue'
import RedirectPage from './components/RedirectPage.vue'
import NotFoundRedirect from './components/NotFoundRedirect.vue'
import BenchmarksPage from './components/BenchmarksPage.vue'
import ExamplesPage from './components/ExamplesPage.vue'
import RegistryBrowser from './components/RegistryBrowser.vue'
import ApiModule from './components/ApiModule.vue'
import ApiCore from './components/ApiCore.vue'
import ApiEcosystem from './components/ApiEcosystem.vue'
import ApiExplorer from './components/ApiExplorer.vue'
import CodeBlock from './components/CodeBlock.vue'
import CodeTabs from './components/CodeTabs.vue'
import ScreenshotFrame from './components/ScreenshotFrame.vue'
import './custom.css'

export default {
  extends: DefaultTheme,
  Layout,
  enhanceApp({ app }) {
    app.component('VersionNav', VersionNav)
    app.component('VersionSwitcher', VersionSwitcher)
    app.component('VersionBanner', VersionBanner)
    app.component('HomePage', HomePage)
    app.component('DocsHome', DocsHome)
    app.component('RedirectPage', RedirectPage)
    app.component('NotFoundRedirect', NotFoundRedirect)
    app.component('BenchmarksPage', BenchmarksPage)
    app.component('ExamplesPage', ExamplesPage)
    app.component('RegistryBrowser', RegistryBrowser)
    app.component('ApiModule', ApiModule)
    app.component('ApiCore', ApiCore)
    app.component('ApiEcosystem', ApiEcosystem)
    app.component('ApiExplorer', ApiExplorer)
    app.component('CodeBlock', CodeBlock)
    app.component('CodeTabs', CodeTabs)
    app.component('ScreenshotFrame', ScreenshotFrame)
  },
} satisfies Theme
