import { AlertTriangle } from 'lucide-react'
import { Component, type ErrorInfo, type ReactNode } from 'react'
import { Button, Card, EmptyState } from './ui'
import { t } from '../i18n'

/**
 * The app's last line of defence: an error thrown while rendering shows a "Something went wrong"
 * card instead of an empty page. Going back (or forward) in history renders the app again, so the
 * browser's Back button recovers from a bad page.
 */
export class ErrorBoundary extends Component<{ children: ReactNode }, { error: Error | null }> {
  state: { error: Error | null } = { error: null }

  static getDerivedStateFromError(error: Error) {
    return { error }
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error(error, info.componentStack)
  }

  componentDidMount() {
    window.addEventListener('popstate', this.reset)
  }

  componentWillUnmount() {
    window.removeEventListener('popstate', this.reset)
  }

  reset = () => {
    if (this.state.error) this.setState({ error: null })
  }

  render() {
    if (!this.state.error) return this.props.children
    return (
      <main className="flex min-h-screen items-center justify-center p-6">
        <Card className="w-full max-w-md" data-crashed>
          <EmptyState
            icon={<AlertTriangle />}
            title={t('shell.crashed')}
            description={t('shell.crashed_help')}
            action={<Button onClick={() => window.location.reload()}>{t('shell.reload')}</Button>}
          />
        </Card>
      </main>
    )
  }
}
